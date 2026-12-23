// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! Putting ReShade next to a game and taking it away again.
//!
//! Rules that make rollback safe:
//!   * DLLs are only ever added; a file of the same name that is not ours stops the install (another ReShade, a
//!     mod), except a d3dcompiler_47.dll the game ships itself: ReShade uses it as it is when it builds Shader Model
//!     5.1, else it is set aside (d3dcompiler_47.dll.deckyreshade-backup) for ours and put back on removal; another
//!     ReShade is set aside the same way, but only when the user asks for it (`Setup::replace`),
//!   * the manifest records every file with its sha256 before we write it, and we delete only files whose hash still
//!     matches; a file that was there already with the same bytes is used as it is and never ours (`theirs`),
//!   * a turn-on that fails takes out what it put in; one cut off (a kill, a power loss) has no `enabled_at` yet and is
//!     taken out at the next start (finish),
//!   * ReShade.ini is created when missing and otherwise only gets our shader folders added; it stays in the game
//!     folder on removal (with ReShadePreset.ini and ReShade.log, which ReShade writes); a first preset written for
//!     AutoHDR is removed with it while nobody has changed it,
//!   * launch options are never touched; the APIs Proton does not load from the game folder by itself (WINE_APIS) get
//!     a Wine DLL override in the game's prefix, for its executable alone, taken out again on removal while it is
//!     still ours.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use dk::Error;
use dk::fs::{Content, WriteOptions};
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Value, json};

use crate::games::{APIS, Game};
use crate::manifest::{Choices, Entry, Files, IniRecord, Manifest, Wine};
use crate::paths::{self, path};

pub const COMPILER: &str = "d3dcompiler_47.dll";
pub const INI: &str = "ReShade.ini";
pub const EXE_GONE: &str =
    "That executable is not in the game's folder any more; close and reopen this menu.";
pub const PRESET: &str = "ReShadePreset.ini";
pub const LOG: &str = "ReShade.log";
const ENGINE_INI: &str = "Engine.ini";
/// a file set aside while ours is in its place: the game's own compiler or another ReShade
const BACKUP: &str = ".deckyreshade-backup";
/// the temp files of 1.x, and of `copy_whole`
const OLD_TMP: &str = ".reshade-tmp";
/// the prefix's HKEY_CURRENT_USER
const REGISTRY: &str = "user.reg";
const WINE_OVERRIDE: &str = "native,builtin";
/// APIs Wine would otherwise take from itself (checked on Proton 9 and 11)
pub const WINE_APIS: [&str; 2] = ["opengl32", "d3d10"];
/// read of a DLL to tell whether it is a ReShade (one is about 5 MB)
const MAX_DLL: u64 = 64 << 20;
const CLOSE_FIRST: &str = "close the game first: Wine writes its settings back when it exits";
pub const CLOSE_FOR_INI: &str = "Close the game first: it writes its Engine.ini when it exits.";

static EXE_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_ .+()-]+\.exe\z").unwrap());
/// An element of a list in ReShade.ini as it is written there: ",," is a comma inside it. ReShade drops empty ones.
static INI_ELEMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?:[^,]|,,)+").unwrap());

/// Files of a build by their name in a game folder.
pub type Sources = Vec<(String, PathBuf)>;

/// Values of an INI file: section -> key -> value.
pub type IniValues = IndexMap<String, IndexMap<String, String>>;

/// `b` in the folder `a`; `b` alone when it starts at the root.
pub fn join(a: &str, b: &str) -> String {
    if b.starts_with('/') || a.is_empty() {
        b.to_owned()
    } else if a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

/// The folder a path is in, "" for a name alone.
pub fn dirname(path: &str) -> String {
    match path.rfind('/') {
        Some(at) => {
            let head = &path[..at + 1];
            match head.trim_end_matches('/') {
                "" => head.to_owned(),
                trimmed => trimmed.to_owned(),
            }
        }
        None => String::new(),
    }
}

/// The last part of a path.
pub fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn lexists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Whether something is there, also a dangling link; an error says neither.
fn there(path: &Path) -> Result<bool, Error> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// The SHA-256 of a file, None when there is none; an error says neither.
fn digest(path: &Path) -> Result<Option<String>, Error> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => dk::fs::sha256_file(path).map(Some),
        Ok(_) => Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// What was taken out of or renamed in a folder is on its disk before the list forgets it: the game may be on another
/// disk than the list.
fn sync_folder(folder: &Path) -> Result<(), Error> {
    #[cfg(test)]
    crate::tests::on_sync(folder)?;
    let Ok(folder) = std::fs::File::open(folder) else {
        return Ok(()); // not there; and Windows opens no folder
    };
    use std::io::ErrorKind::{InvalidInput, Unsupported};
    match folder.sync_all() {
        Err(e) if !matches!(e.kind(), InvalidInput | Unsupported) => Err(e.into()),
        _ => Ok(()), // not every file system can
    }
}

/// Whether a path goes through a link that leads nowhere: what it led to can be on a drive that is out.
fn dead_link(path: &Path) -> bool {
    let nearest = path.ancestors().find(|p| lexists(p));
    nearest.is_some_and(|p| !p.exists())
}

/// The version in a ReShade DLL of any origin (its log line; empty when it has none), `None` for another file.
fn reshade_version(path: &Path) -> Option<String> {
    static LINE: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
        regex::bytes::Regex::new(r"crosire's ReShade version '(\d+\.\d+\.\d+)?").unwrap()
    });
    let mut data = vec![];
    let file = std::fs::File::open(path).ok()?;
    file.take(MAX_DLL).read_to_end(&mut data).ok()?;
    let version = LINE.captures(&data)?.get(1).map(|v| v.as_bytes());
    Some(String::from_utf8_lossy(version.unwrap_or_default()).into_owned())
}

/// DLLs in the place of ReShade's that are neither ours nor the build in use (`build`): for a game set up, whatever
/// has taken the place of its DLL; for another game, every ReShade in `folder`.
/// `set_up_there`: the entries of that folder (`of_folder`).
pub fn others(
    folder: &str,
    entry: Option<&Entry>,
    set_up_there: &[Entry],
    build: &Path,
) -> Vec<Value> {
    let set_up = entry.map(|e| e.api.as_str());
    let mut current = None;
    let mut found = vec![];
    for api in APIS {
        let dll = path(folder).join(format!("{api}.dll"));
        if set_up.is_some_and(|a| a != api) || !dll.is_file() {
            continue;
        }
        let Ok(digest) = dk::fs::sha256_file(&dll) else {
            continue;
        };
        let current = current.get_or_insert_with(|| dk::fs::sha256_file(build).ok());
        if current.as_ref() == Some(&digest)
            || put_there(set_up_there, &format!("{api}.dll"), &digest)
        {
            continue;
        }
        let version = reshade_version(&dll);
        if set_up.is_some() || version.is_some() {
            found.push(json!({"api": api, "reshade": version.is_some(), "version": version.unwrap_or_default()}));
        }
    }
    found
}

/// Every game set up in that folder: a Steam game and a shortcut to its executable share their files.
pub fn of_folder(manifest: &Manifest, folder: &str) -> Vec<Entry> {
    let here = |e: &&Entry| same_folder(&e.target_dir, folder);
    manifest.entries.values().filter(here).cloned().collect()
}

/// Whether two paths lead to one folder: a library or a shortcut can go through a link.
fn same_folder(a: &str, b: &str) -> bool {
    let real = |folder: &str| dk::fs::realpath(&absolute(path(folder)));
    a == b || real(a) == real(b)
}

/// Those of them for a program of the same bitness: the others' files do not work in it.
fn of_bits(mut there: Vec<Entry>, bits: u32) -> Vec<Entry> {
    there.retain(|e| e.bits == bits);
    there
}

/// Whether one of them put this file there.
fn put_there(set_up_there: &[Entry], name: &str, digest: &str) -> bool {
    set_up_there.iter().any(|e| e.wrote(name, digest))
}

/// Whether another file in the place of ReShade's DLL may be set aside for it: only a ReShade, when the user asks for
/// it, with no different file set aside before.
fn may_set_aside(
    target: &str,
    dll: &str,
    digest: &str,
    there: &[Entry],
    replace: bool,
) -> Result<(), Error> {
    let file = join(target, dll);
    if put_there(there, dll, digest) {
        return Err(Error::refusal(format!(
            "{dll} in this folder is for another game entry, whose program has another bitness; turn ReShade off there \
             first"
        )));
    }
    if reshade_version(&path(&file)).is_none() {
        return Err(not_ours(dll));
    }
    if !replace {
        return Err(Error::refusal(format!(
            "{dll} in the game folder is a ReShade that DeckyReshade did not put there; leaving it alone. The game's \
             page has a button that replaces it (if you do not see it, turn ReShade off here first)."
        )));
    }
    backup_free(&file, dll, digest)
}

/// Refuses when a different file was set aside under that name before.
fn backup_free(file: &str, name: &str, digest: &str) -> Result<(), Error> {
    let backup = backup_of(file);
    if !lexists(&backup) || dk::fs::sha256_file(&backup).is_ok_and(|b| b == digest) {
        return Ok(());
    }
    Err(Error::refusal(format!(
        "{name}{BACKUP}, set aside earlier in the game folder, is another file than {name}; leaving both alone. Move \
         or delete one of them, then try again."
    )))
}

/// Refuses when ReShade's DLL could not go into `target`; asked before a game is turned off to be set up again, so that
/// it stays on as it is.
pub fn check_dll(
    manifest: &Manifest,
    appid: u64,
    target: &str,
    api: &str,
    bits: u32,
    build: &Path,
    replace: bool,
) -> Result<(), Error> {
    let dll = format!("{api}.dll");
    let Ok(digest) = dk::fs::sha256_file(&path(&join(target, &dll))) else {
        return Ok(()); // nothing there, or a dangling link
    };
    let there = of_folder(manifest, target);
    // this game's own file goes when it is turned off, unless the folder's other entry has it in use for another bitness
    let own = manifest.entries.get(&appid);
    let own = own.is_some_and(|e| same_folder(&e.target_dir, target) && e.wrote(&dll, &digest));
    let stays = manifest.entries.iter().any(|(id, e)| {
        *id != appid
            && same_folder(&e.target_dir, target)
            && e.bits != bits
            && (e.files.contains_key(&dll) || e.theirs.contains(&dll))
    });
    if own && !stays {
        return Ok(());
    }
    if put_there(&of_bits(there.clone(), bits), &dll, &digest)
        || dk::fs::sha256_file(build).is_ok_and(|b| b == digest)
    {
        return Ok(());
    }
    may_set_aside(target, &dll, &digest, &there, replace)
}

fn sm51(path: &Path) -> Result<bool, Error> {
    let data = std::fs::read(path)?;
    Ok(data.windows(6).any(|w| w == b"vs_5_1"))
}

/// What the user pastes into a game's launch options when they manage them (ReShade version page → Use launch options).
/// n,b also for the compiler: when our DLL is gone but the option stays, Wine falls back to its own.
pub fn launch_options(api: &str) -> String {
    format!("WINEDLLOVERRIDES=\"d3dcompiler_47=n,b;{api}=n,b\" %command%")
}

/// The game's Proton prefix folder (`compatdata/<appid>`), "" before its first start. A Steam game's is in its own
/// library, a shortcut's in Steam's main one.
pub fn wine_prefix(game: &Game, steam_root: &Path) -> String {
    let mut libraries = vec![];
    if !game.nonsteam {
        libraries.push(dirname(&dirname(&game.install_dir)));
    }
    libraries.push(paths::text(&steam_root.join("steamapps")));
    for steamapps in libraries {
        let prefix = join(&join(&steamapps, "compatdata"), &game.appid.to_string());
        if registry_path(&prefix).is_file() {
            return prefix;
        }
    }
    String::new()
}

/// `path` from the root, for `dk::fs::realpath`.
pub fn absolute(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

/// Whether a process runs in the prefix (the game, its launcher, a wineserver still closing). Wine keeps the registry
/// in memory and writes it back on exit, so a change made meanwhile would be lost.
pub fn prefix_in_use(prefix: &str) -> bool {
    let real = dk::fs::realpath(&absolute(path(prefix)));
    let with_pfx = real.join("pfx");
    let Ok(pids) = std::fs::read_dir("/proc") else {
        return false;
    };
    for pid in pids.flatten() {
        let name = pid.file_name();
        if !name
            .to_str()
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let Ok(env) = std::fs::read(pid.path().join("environ")) else {
            continue; // gone, or not ours to read (a Proton game runs as the same user)
        };
        for var in env.split(|b| *b == 0) {
            let (name, value) = match var.iter().position(|b| *b == b'=') {
                Some(at) => (&var[..at], &var[at + 1..]),
                None => (var, &[][..]),
            };
            if (name == b"STEAM_COMPAT_DATA_PATH" || name == b"WINEPREFIX") && !value.is_empty() {
                let value = dk::fs::realpath(&absolute(path(&paths::decode(value))));
                if value == real || value == with_pfx {
                    return true;
                }
            }
        }
    }
    false
}

/// The key as Wine writes it in user.reg, backslashes doubled; Wine matches the exe name without case.
fn section(exe: &str) -> String {
    format!("[Software\\\\Wine\\\\AppDefaults\\\\{exe}\\\\DllOverrides]")
}

fn registry_path(prefix: &str) -> PathBuf {
    path(prefix).join("pfx").join(REGISTRY)
}

/// The registry's lines as bytes, split at "\n".
fn registry(prefix: &str) -> Result<Vec<Vec<u8>>, std::io::Error> {
    let data = std::fs::read(registry_path(prefix))?;
    Ok(data.split(|b| *b == b'\n').map(<[u8]>::to_vec).collect())
}

fn save_registry(prefix: &str, lines: &[Vec<u8>]) -> Result<(), Error> {
    let data = lines.join(&b'\n');
    dk::fs::write_atomic(
        &registry_path(prefix),
        dk::fs::Content::Bytes(&data),
        &Default::default(),
    )?;
    Ok(())
}

fn lower_starts(line: &[u8], prefix: &str) -> bool {
    line.len() >= prefix.len() && line[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// (index of the section's header, index after its last line).
fn find_section(lines: &[Vec<u8>], exe: &str) -> Option<(usize, usize)> {
    let header = section(exe);
    let start = lines.iter().position(|l| lower_starts(l, &header))?; // followed by " <modified time>"
    let mut end = start + 1;
    while end < lines.len() && !lines[end].is_empty() && !lines[end].starts_with(b"[") {
        end += 1;
    }
    Some((start, end))
}

/// Wine loads dll from the game folder first, for this executable only. `Ok(true)` when we added it, `Ok(false)` when
/// the same value was already there (not ours to take away). Another value for the DLL is the user's: refused.
/// `record` runs only when the value is not there, right before it is added.
fn set_dll_override(
    prefix: &str,
    exe: &str,
    dll: &str,
    record: impl FnOnce() -> Result<(), Error>,
) -> Result<bool, Error> {
    if !EXE_NAME.is_match(exe) {
        // Wine would escape other characters in the key
        return Err(Error::refusal(format!(
            "the executable's name ({}) is not one the plugin can set Wine up for; turn on \"Use launch \
             options\" (ReShade version page) instead",
            paths::shown(exe)
        )));
    }
    let mut lines = registry(prefix)?;
    let value = format!("\"{dll}\"=\"{WINE_OVERRIDE}\"").into_bytes();
    match find_section(&lines, exe) {
        None => {
            if lines.last().is_some_and(Vec::is_empty) {
                lines.pop();
            }
            lines.push(vec![]);
            lines.push(format!("{} {}", section(exe), dk::time::now_secs()).into_bytes());
            lines.push(value);
            lines.push(vec![]);
        }
        Some((start, end)) => {
            let current = lines[start + 1..end]
                .iter()
                .find(|l| lower_starts(l, &format!("\"{dll}\"=")));
            if current == Some(&value) {
                return Ok(false);
            }
            if current.is_some() {
                return Err(Error::refusal(format!(
                    "this game already has its own Wine setting for {dll}; leaving it alone. Turn on \"Use launch \
                     options\" (ReShade version page) instead"
                )));
            }
            lines.insert(end, value);
        }
    }
    record()?;
    save_registry(prefix, &lines)?;
    Ok(true)
}

/// Take out what set_dll_override added; a value changed since is no longer ours and stays.
fn remove_dll_override(prefix: &str, exe: &str, dll: &str) -> Result<(), Error> {
    let mut lines = match registry(prefix) {
        Ok(lines) => lines,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()), // the prefix was deleted, the setting too
        Err(e) => return Err(e.into()),
    };
    let value = format!("\"{dll}\"=\"{WINE_OVERRIDE}\"").into_bytes();
    let Some((start, end)) = find_section(&lines, exe) else {
        return Ok(());
    };
    if !lines[start + 1..end].contains(&value) {
        return Ok(());
    }
    let body: Vec<Vec<u8>> = lines[start + 1..end]
        .iter()
        .filter(|l| **l != value)
        .cloned()
        .collect();
    if body.iter().any(|l| !l.starts_with(b"#")) {
        lines.splice(start + 1..end, body);
    } else {
        // only Wine's time stamp left: the section goes, with the blank line before it
        let from = if start > 0 && lines[start - 1].is_empty() {
            start - 1
        } else {
            start
        };
        lines.drain(from..end);
    }
    save_registry(prefix, &lines)
}

/// A Linux path as Proton's Z: drive sees it.
fn wine_path(path: &str) -> String {
    format!("Z:{}", path.replace('/', "\\"))
}

/// ReShade.ini keys -> our folder for them as written there, searched recursively as the official installer sets it up.
fn search_paths(shaders_dir: &str) -> [(&'static str, String); 2] {
    let root = wine_path(shaders_dir).replace(',', ",,");
    [
        ("EffectSearchPaths", format!("{root}\\Shaders\\**")),
        ("TextureSearchPaths", format!("{root}\\Textures\\**")),
    ]
}

/// The lines of a text whose line ends are "\n", "\r\n" or "\r", without them.
fn lines(text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.lines().map(str::to_owned).collect()
}

/// A new ReShade.ini: our shader folders, presets next to the game, no first-run tutorial.
fn ini_text(shaders_dir: &str) -> String {
    let mut text = String::from("[GENERAL]\n");
    for (key, value) in search_paths(shaders_dir) {
        text += &format!("{key}={value}\n");
    }
    text + "PresetPath=.\\ReShadePreset.ini\n\n[OVERLAY]\nTutorialProgress=4\n"
}

/// An existing ReShade.ini with our shader folders added to its search paths (the user's paths stay).
fn with_shader_paths(text: &str, shaders_dir: &str) -> String {
    let ours = search_paths(shaders_dir);
    let mut lines = lines(text);
    let general = |l: &String| l.trim().to_uppercase() == "[GENERAL]";
    if !lines.iter().any(general) {
        // before the keys are read: those above every section are in it from now on
        lines.splice(0..0, ["[GENERAL]".to_owned(), String::new()]);
    }
    let (mut section, mut seen) = (String::new(), vec![]);
    for line in lines.iter_mut() {
        let stripped = line.trim();
        if stripped.starts_with('[') {
            section = stripped.to_uppercase();
            continue;
        }
        let entry = line.trim_matches([' ', '\t']).to_owned();
        let Some((key, value)) = entry.split_once('=') else {
            continue;
        };
        let Some((_, our)) = ours.iter().find(|(k, _)| *k == key) else {
            continue;
        };
        if section != "[GENERAL]" {
            continue;
        }
        seen.push(key.to_owned());
        let mut paths: Vec<&str> = INI_ELEMENT.find_iter(value).map(|m| m.as_str()).collect();
        if !paths.contains(&our.as_str()) {
            paths.push(our);
            *line = format!("{key}={}", paths.join(","));
        }
    }
    let missing = ours
        .iter()
        .filter(|(k, _)| !seen.iter().any(|s| s == k))
        .map(|(k, v)| format!("{k}={v}"));
    let at = lines.iter().position(general).expect("added above") + 1;
    lines.splice(at..at, missing);
    lines.join("\n") + "\n"
}

/// An INI text with values set: an existing key gets the value, a missing one goes at the top of its section, a missing
/// section at the end; everything else stays. Sections and keys match without case.
fn with_values(text: &str, values: &IniValues) -> String {
    let mut lines = lines(text);
    for (section, keys) in values {
        let wanted = format!("[{section}]").to_lowercase();
        let Some(start) = lines.iter().position(|l| l.trim().to_lowercase() == wanted) else {
            while lines.last().is_some_and(|l| l.trim().is_empty()) {
                lines.pop();
            }
            if !lines.is_empty() {
                lines.push(String::new());
            }
            lines.push(format!("[{section}]"));
            lines.extend(keys.iter().map(|(k, v)| format!("{k}={v}")));
            continue;
        };
        for (key, value) in keys {
            let end = (start + 1..lines.len())
                .find(|i| lines[*i].trim().starts_with('['))
                .unwrap_or(lines.len());
            let at = (start + 1..end).find(|i| {
                let stripped = lines[*i].trim();
                let name = stripped.split_once('=').map_or(stripped, |(k, _)| k);
                name.trim().to_lowercase() == key.to_lowercase()
            });
            match at {
                None => lines.insert(start + 1, format!("{key}={value}")),
                Some(at) => lines[at] = format!("{key}={value}"),
            }
        }
    }
    lines.join("\n") + "\n"
}

/// ReShade.ini with the AutoHDR add-on's switch on: `[HDR] EnableHDR=1`.
fn with_hdr(text: &str) -> String {
    let switch = IndexMap::from([("EnableHDR".to_owned(), "1".to_owned())]);
    with_values(text, &IndexMap::from([("HDR".to_owned(), switch)]))
}

/// The Unreal Engine project a game is: the folder holding the exe's Binaries, or the one folder beside Engine with
/// Binaries and Content; "" when unclear.
pub fn unreal_project(install_dir: &str, exe: &str) -> String {
    let exe = exe.replace('\\', "/");
    let parts: Vec<&str> = exe.split('/').collect();
    if parts[1..].contains(&"Binaries") {
        let at = parts.iter().position(|p| *p == "Binaries").expect("found");
        // the last one when Binaries is the first part
        let before = if at == 0 {
            parts[parts.len() - 1]
        } else {
            parts[at - 1]
        };
        if before.to_lowercase() != "engine" {
            return before.to_owned();
        }
    }
    let Ok(list) = std::fs::read_dir(path(install_dir)) else {
        return String::new();
    };
    let mut names: Vec<String> = list
        .flatten()
        .map(|e| paths::text(Path::new(&e.file_name())))
        .collect();
    names.sort();
    let found: Vec<String> = names
        .into_iter()
        .filter(|n| {
            let dir = path(install_dir).join(path(n));
            n.to_lowercase() != "engine"
                && dir.join("Binaries").is_dir()
                && dir.join("Content").is_dir()
        })
        .collect();
    match found.as_slice() {
        [one] => one.clone(),
        _ => String::new(),
    }
}

/// The game's Engine.ini in its prefix (%LOCALAPPDATA%\<project>\Saved\Config\<platform>), "" while the game has not
/// made that folder yet: Windows for Unreal Engine 5, WindowsNoEditor for 4.
pub fn engine_ini_path(prefix: &str, project: &str) -> String {
    let base = [
        "pfx",
        "drive_c",
        "users",
        "steamuser",
        "AppData",
        "Local",
        project,
        "Saved",
        "Config",
    ]
    .iter()
    .fold(prefix.to_owned(), |p, part| join(&p, part));
    for platform in ["Windows", "WindowsNoEditor"] {
        let folder = join(&base, platform);
        if path(&folder).is_dir() {
            return join(&folder, ENGINE_INI);
        }
    }
    String::new()
}

fn mode_of(path: &Path) -> Result<u32, Error> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Ok(std::fs::metadata(path)?.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        let _ = std::fs::metadata(path)?;
        Ok(0o644)
    }
}

fn chmod(path: &Path, mode: u32) -> Result<(), Error> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    {
        let mut permissions = std::fs::metadata(path)?.permissions();
        permissions.set_readonly(mode & 0o200 == 0);
        std::fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

/// A copy with the mode and the times of the file, whole or not there at all.
fn copy_whole(src: &Path, dst: &Path) -> Result<(), Error> {
    let tmp = old_tmp(dst);
    let _ = std::fs::remove_file(&tmp); // a read-only one of a kill could not be written over
    let result = (|| -> Result<(), Error> {
        let mut from = std::fs::File::open(src)?;
        let mut to = std::fs::File::create(&tmp)?;
        std::io::copy(&mut from, &mut to)?;
        let meta = from.metadata()?;
        let times = std::fs::FileTimes::new()
            .set_accessed(meta.accessed()?)
            .set_modified(meta.modified()?);
        to.set_times(times)?;
        to.sync_all()?;
        drop(to);
        chmod(&tmp, mode_of(src)?)?;
        Ok(std::fs::rename(&tmp, dst)?)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp); // the first error is the one to report
    }
    result
}

/// How a config file is encoded, so it is written back as it was read: Unreal Engine saves one with non-ASCII text in
/// UTF-16, any other in UTF-8.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Encoding {
    Utf8,
    /// with a byte order mark
    Utf8Bom,
    /// read in the order its mark says, written little-endian
    Utf16,
}

impl Encoding {
    fn of(data: &[u8]) -> Self {
        if data.starts_with(b"\xff\xfe") || data.starts_with(b"\xfe\xff") {
            Self::Utf16
        } else if data.starts_with(b"\xef\xbb\xbf") {
            Self::Utf8Bom
        } else {
            Self::Utf8
        }
    }

    /// The text without its mark; what cannot be read is U+FFFD.
    // deliberate: no `Encoding::decode(` in a proptest; `text_comes_back_from_every_encoding` calls it on each value
    fn decode(self, data: &[u8]) -> String {
        match self {
            Self::Utf16 => {
                let big = data.starts_with(b"\xfe\xff");
                let (units, rest) = data[2..].as_chunks::<2>();
                let units = units.iter().map(|unit| match big {
                    true => u16::from_be_bytes(*unit),
                    false => u16::from_le_bytes(*unit),
                });
                let text = char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}'));
                let cut = (!rest.is_empty()).then_some('\u{fffd}');
                text.chain(cut).collect()
            }
            Self::Utf8Bom => String::from_utf8_lossy(&data[3..]).into_owned(),
            Self::Utf8 => String::from_utf8_lossy(data).into_owned(),
        }
    }

    fn encode(self, text: &str) -> Vec<u8> {
        let units = text.encode_utf16().flat_map(u16::to_le_bytes);
        match self {
            Self::Utf16 => [0xff, 0xfe].into_iter().chain(units).collect(),
            Self::Utf8Bom => [b"\xef\xbb\xbf", text.as_bytes()].concat(),
            Self::Utf8 => text.as_bytes().to_vec(),
        }
    }
}

/// Where a file set aside waits.
fn backup_of(file: &str) -> PathBuf {
    path(&format!("{file}{BACKUP}"))
}

/// A file being written, as 1.x named it.
fn old_tmp(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(OLD_TMP);
    name.into()
}

/// Puts a DLL or add-on into a game folder: a copy, not a hard link (a tool overwriting one game's dxgi.dll in place must
/// not change every other game), whole or not there at all. A link of that name goes, never the file it leads to; the
/// folder itself may be a link (a game moved to another drive).
fn place(dst: &str, data: &[u8]) -> Result<(), Error> {
    if path(dst).is_symlink() {
        std::fs::remove_file(path(dst))?;
    }
    let folder = dk::fs::realpath(&absolute(path(&dirname(dst))));
    let options = WriteOptions {
        mode: Some(0o644),
        no_links: Some(true),
        ..Default::default()
    };
    dk::fs::write_atomic(
        &folder.join(path(basename(dst))),
        Content::Bytes(data),
        &options,
    )?;
    Ok(())
}

/// A text as Windows programs keep it.
fn crlf(text: &str) -> Vec<u8> {
    text.replace('\n', "\r\n").into_bytes()
}

/// Writes one of the user's text files (a linked one where it leads to).
fn write_text(dst: &str, data: &[u8]) -> Result<(), Error> {
    dk::fs::write_atomic(&path(dst), Content::Bytes(data), &Default::default())?;
    Ok(())
}

/// A first ReShadePreset.ini for AutoHDR games, with Pumbo's AdvancedAutoHDR switched on.
pub fn autohdr_preset() -> String {
    let techniques = "AdvancedAutoHDR@AdvancedAutoHDR.fx";
    format!("Techniques={techniques}\nTechniqueSorting={techniques}\n")
}

/// Files about to be written into a game folder: what is recorded is the hash of the very bytes written, also when the
/// source is replaced meanwhile.
struct NewFile {
    name: String,
    sha256: String,
    data: Vec<u8>,
    /// the file of ours that is in its place now
    found: Option<String>,
}

/// What turning a game on does with the files of its build.
#[derive(Default)]
struct Plan {
    /// ours to write
    put: Vec<NewFile>,
    /// there before us with the same bytes: they work, and stay when the game is turned off
    theirs: Vec<String>,
    /// moved out of the way first: the game's own compiler, too old for ReShade, or another ReShade
    set_aside: Files,
}

/// Engine.ini to change: its path and the values to set.
pub struct EngineIni {
    pub path: String,
    pub values: IniValues,
}

/// What enable puts into a game.
pub struct Setup<'a> {
    pub game: &'a Game,
    pub exe: &'a str,
    pub api: &'a str,
    pub bits: u32,
    pub sources: Sources,
    pub shaders_dir: &'a str,
    /// the game's Proton prefix when the API needs a Wine DLL override there
    pub prefix: &'a str,
    /// ReShadePreset.ini to start with when the game has none
    pub preset: Option<String>,
    /// more ReShade.ini values (a RenoDX mod's)
    pub settings: IniValues,
    pub engine_ini: Option<EngineIni>,
    /// the user asked for it: another ReShade in the place of ours is set aside
    pub replace: bool,
    pub choices: Choices,
}

impl Setup<'_> {
    /// The folder of the program, where the files go.
    fn target(&self) -> String {
        dirname(&join(&self.game.install_dir, self.exe))
    }
}

fn wrap(what: &str, e: Error) -> Error {
    match e.is_os() {
        true => Error::refusal(format!("{what} ({})", e.shown())),
        false => e,
    }
}

/// Install ReShade for one game; when that fails, a game that was off is left as it was, and one whose file was already
/// being set aside is turned off, which puts it back.
pub fn enable(manifest: &mut Manifest, setup: &Setup) -> Result<(), Error> {
    check_there(setup)?;
    let appid = setup.game.appid;
    let on = |m: &Manifest| {
        let entry = m.entries.get(&appid);
        entry.is_some_and(|e| e.enabled_at.is_some())
    };
    let was_on = on(manifest);
    let result = turn_on(manifest, setup);
    #[cfg(test)] // a killed process undoes nothing
    if let Err(e) = &result
        && e.name() == dk::fs::fault::KILLED
    {
        return result;
    }
    if result.is_err()
        && !(was_on && on(manifest))
        && manifest.entries.contains_key(&appid)
        && let Err(e) = disable(manifest, appid)
    {
        error!(
            "enable {appid}: not all undone, the next start tries again: {}",
            e.message()
        );
    }
    result
}

/// The game may have been moved or removed since the library was scanned, and a write makes the folders it misses.
fn check_there(setup: &Setup) -> Result<(), Error> {
    if !path(&join(&setup.game.install_dir, setup.exe)).is_file() {
        return Err(Error::refusal(EXE_GONE));
    }
    if let Some(ini) = &setup.engine_ini
        && (dead_link(&path(&ini.path)) || !path(&dirname(&ini.path)).is_dir())
    {
        return Err(Error::refusal(
            "The game's settings folder is not available (is its SD card in?).",
        ));
    }
    Ok(())
}

/// Turn a game off and on again with other choices. What was set aside in its folder stays so (the user has not turned
/// ReShade off there); when this fails, the game is off and has it back, unless it was refused before any change.
pub fn set_up_again(manifest: &mut Manifest, setup: &Setup, build: &Path) -> Result<(), Error> {
    let appid = setup.game.appid;
    let (api, bits, replace) = (setup.api, setup.bits, setup.replace);
    let target = setup.target();
    check_there(setup)?;
    check_dll(manifest, appid, &target, api, bits, build, replace)?;
    turn_off(manifest, appid, Some(setup))?;
    enable(manifest, setup)
}

/// The order matters: every step is in the list on disk before it happens, so one cut off anywhere can be undone.
fn turn_on(manifest: &mut Manifest, setup: &Setup) -> Result<(), Error> {
    let appid = setup.game.appid;
    let target = setup.target();
    let old = manifest.entries.get(&appid).cloned();
    if let Some(old) = &old
        && (old.target_dir != target || old.api != setup.api)
    {
        return Err(Error::refusal(
            "ReShade is set up for another executable or API here; turn it off first",
        ));
    }
    let mut entry = old.unwrap_or_else(|| Entry::new(&setup.game.name, &target));
    let plan = plan(manifest, &entry, setup, read_sources(&setup.sources)?)?;
    entry.exe = setup.exe.to_owned();
    entry.api = setup.api.to_owned();
    entry.bits = setup.bits;
    if !plan.theirs.is_empty() {
        entry.theirs = plan.theirs;
    }
    let mut change = Change {
        manifest,
        appid,
        entry,
    };
    change.override_dll(setup)?;
    change
        .set_aside(&plan.set_aside)
        .and_then(|()| change.put_files(&plan.put))
        .and_then(|()| write_reshade_ini(&target, setup))
        .and_then(|()| change.write_first_preset(setup))
        .map_err(|e| wrap("could not write to the game folder", e))?;
    change
        .change_engine_ini(setup)
        .map_err(|e| wrap("could not change the game's Engine.ini", e))?;
    change.entry.turned_on(&setup.choices);
    change.save()
}

fn read_sources(sources: &Sources) -> Result<Vec<NewFile>, Error> {
    let read = |(name, src): &(String, PathBuf)| {
        let data = std::fs::read(src)?;
        Ok(NewFile {
            name: name.clone(),
            sha256: dk::fs::sha256(&data),
            data,
            found: None,
        })
    };
    sources.iter().map(read).collect()
}

/// Sorts a build's files by what is in their places now; refused when one of them is nothing the plugin may touch.
/// `known` is the game's entry, an empty one when it is off.
fn plan(
    manifest: &Manifest,
    known: &Entry,
    setup: &Setup,
    new: Vec<NewFile>,
) -> Result<Plan, Error> {
    let target = &known.target_dir;
    let dll = format!("{}.dll", setup.api);
    let there = of_folder(manifest, target);
    let same_bits = of_bits(there.clone(), setup.bits);
    let mut plan = Plan::default();
    for mut file in new {
        let name = &file.name;
        let place = path(target).join(name);
        if !lexists(&place) {
            plan.put.push(file);
            continue;
        }
        let Ok(found) = dk::fs::sha256_file(&place) else {
            if !known.files.contains_key(name) {
                plan.put.push(file); // a dangling link left by another ReShade tool
                continue;
            }
            return Err(not_ours(name));
        };
        if known.wrote(name, &found) {
            file.found = Some(found);
            plan.put.push(file);
        } else if found == file.sha256 {
            plan.theirs.push(file.name);
        } else if put_there(&same_bits, name, &found) {
            file.found = Some(found);
            plan.put.push(file); // an older build of ours, from the folder's other entry
        } else if name == COMPILER {
            if !sm51(&place)? {
                plan.set_aside.insert(name.clone(), found);
                plan.put.push(file);
            } // else the game's own compiler works for ReShade too
        } else if *name == dll {
            may_set_aside(target, name, &found, &there, setup.replace)?;
            if known.theirs.contains(name) {
                plan.theirs.push(name.clone()); // until it is set aside
            }
            plan.set_aside.insert(name.clone(), found);
            plan.put.push(file);
        } else {
            return Err(not_ours(name));
        }
    }
    Ok(plan)
}

fn not_ours(name: &str) -> Error {
    Error::refusal(format!(
        "{name} already exists in the game folder and is not ours (another ReShade or a mod?); leaving it alone"
    ))
}

/// A game being turned on, with its entry as it will be in the list.
struct Change<'a> {
    manifest: &'a mut Manifest,
    appid: u64,
    entry: Entry,
}

impl Change<'_> {
    fn save(&mut self) -> Result<(), Error> {
        self.manifest.record(self.appid, &mut self.entry)
    }

    /// The Wine setting for an API that Proton does not load from the game folder by itself.
    fn override_dll(&mut self, setup: &Setup) -> Result<(), Error> {
        // in a game that is not on, a setting in the list may have been cut off before it got into user.reg
        let on = self.entry.enabled_at.is_some();
        if setup.prefix.is_empty() || (on && self.entry.wine.is_some()) {
            return Ok(());
        }
        if prefix_in_use(setup.prefix) {
            return Err(Error::refusal(CLOSE_FIRST));
        }
        let exe = basename(setup.exe);
        let before = self.entry.clone();
        // recorded first, and only when the user does not have the same setting: what is recorded is ours to take out
        let record = || {
            self.entry.wine = Some(Wine {
                prefix: setup.prefix.to_owned(),
                exe: exe.to_owned(),
                dll: setup.api.to_owned(),
            });
            self.entry.enabled_at = None; // also in a game that was on: cut off here, finish cleans up
            self.save()
        };
        let set = set_dll_override(setup.prefix, exe, setup.api, record);
        let recorded = self.entry.wine.clone();
        if set.is_err() && recorded.is_some() {
            self.entry = before;
            let _ = self.save(); // the first error is the one to report
        } else if recorded.is_some() && before.enabled_at.is_some() {
            self.entry = before; // on as before, whatever comes of the rest
            self.entry.wine = recorded;
            self.save()?;
        }
        set.map_err(|e| wrap("could not change the game's Wine settings", e))?;
        Ok(())
    }

    fn set_aside(&mut self, files: &Files) -> Result<(), Error> {
        for (name, sha256) in files {
            let file = join(&self.entry.target_dir, name);
            backup_free(&file, name, sha256)?;
            // recorded first: put back on removal even if the plugin stops right after the move
            self.entry.backups.insert(name.clone(), sha256.clone());
            self.entry.theirs.retain(|t| t != name);
            self.entry.enabled_at = None; // also in a game that was on: cut off here, finish puts it back
            self.save()?;
            std::fs::rename(path(&file), backup_of(&file))?;
        }
        Ok(())
    }

    fn put_files(&mut self, files: &[NewFile]) -> Result<(), Error> {
        for file in files {
            let found = file.found.as_deref();
            self.entry.will_write(&file.name, &file.sha256, found);
        }
        self.save()?; // before the first file exists, so a crash can still be undone
        for file in files {
            place(&join(&self.entry.target_dir, &file.name), &file.data)?;
        }
        self.entry.replacing.clear();
        Ok(())
    }

    /// Recorded like a DLL: turning the feature off removes it again, unless the user's edits made it theirs.
    fn write_first_preset(&mut self, setup: &Setup) -> Result<(), Error> {
        let file = join(&self.entry.target_dir, PRESET);
        let Some(preset) = setup.preset.as_ref().filter(|_| !path(&file).exists()) else {
            return Ok(());
        };
        let data = crlf(preset);
        self.entry.will_write(PRESET, &dk::fs::sha256(&data), None);
        self.save()?;
        write_text(&file, &data)
    }

    /// Our values in the game's Engine.ini, the file then read-only as the RenoDX list asks (the game would write it
    /// back); the original set aside beside it, recorded before anything changes.
    fn change_engine_ini(&mut self, setup: &Setup) -> Result<(), Error> {
        let Some(ini) = &setup.engine_ini else {
            return Ok(());
        };
        if self.entry.engine_ini.is_some() {
            return Ok(());
        }
        self.manifest.entries.insert(self.appid, self.entry.clone()); // all files are in place, whatever comes of this
        let file = path(&ini.path);
        let (data, mode) = match std::fs::read(&file) {
            Ok(data) => (Some(data), Some(mode_of(&file)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (None, None),
            Err(e) => return Err(e.into()),
        };
        let bytes = data.as_deref().unwrap_or(&[]);
        let encoding = Encoding::of(bytes);
        let text = encoding.decode(bytes);
        let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let new = with_values(&text.replace("\r\n", "\n"), &ini.values).replace('\n', eol);
        let new = encoding.encode(&new);
        let backup = backup_of(&ini.path);
        if let Some(data) = &data
            && lexists(&backup)
            && dk::fs::sha256_file(&backup)? != dk::fs::sha256(data)
        {
            return Err(Error::refusal(format!(
                "{ENGINE_INI}{BACKUP} in the game's settings is not its {ENGINE_INI}; leaving both alone"
            )));
        }
        self.entry.engine_ini = Some(IniRecord {
            path: ini.path.clone(),
            existed: Some(data.is_some()),
            mode,
            sha256: dk::fs::sha256(&new),
        });
        self.save()?;
        if data.is_some() {
            copy_whole(&file, &backup)?;
        }
        let options = WriteOptions {
            mode: Some(0o444),
            ..Default::default()
        };
        dk::fs::write_atomic(&file, Content::Bytes(&new), &options)?;
        Ok(())
    }
}

/// ReShade.ini next to the game: a new one, or the one there with our shader folders and the values asked for.
fn write_reshade_ini(target: &str, setup: &Setup) -> Result<(), Error> {
    let ini = join(target, INI);
    let text = match path(&ini).exists() {
        true => {
            let data = std::fs::read(path(&ini))?;
            let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data);
            let text = String::from_utf8_lossy(data).into_owned();
            Some(text.replace("\r\n", "\n").replace('\r', "\n"))
        }
        false => None,
    };
    let mut updated = match &text {
        None => ini_text(setup.shaders_dir),
        Some(text) => with_shader_paths(text, setup.shaders_dir),
    };
    if setup.choices.autohdr {
        updated = with_hdr(&updated);
    }
    if !setup.settings.is_empty() {
        updated = with_values(&updated, &setup.settings);
    }
    if text.is_none_or(|text| updated != text) {
        write_text(&ini, &crlf(&updated))?;
    }
    Ok(())
}

/// Put the game's Engine.ini back as it was, while it is still what we wrote.
fn undo_engine_ini(entry: &mut Entry, kept: &mut Vec<String>) -> Result<(), Error> {
    let Some(ini) = entry.engine_ini.clone() else {
        return Ok(());
    };
    let Some(existed) = ini.existed else {
        // whose file it is cannot be told, so it and the original beside it stay
        kept.push(ENGINE_INI.into());
        entry.engine_ini = None;
        return Ok(());
    };
    let (file, backup) = (path(&ini.path), backup_of(&ini.path));
    if dead_link(&file) {
        return Err(Error::refusal("its link leads nowhere (is its drive in?)"));
    }
    if file.is_dir() {
        kept.push(ENGINE_INI.into()); // the user's, and the original stays beside it
        entry.engine_ini = None;
        return Ok(());
    }
    let current = digest(&file)?;
    // what a kill left beside it
    let _ = std::fs::remove_file(old_tmp(&backup));
    let _ = dk::fs::sweep_temp(&path(&dirname(&ini.path)));
    let original = digest(&backup)?;
    let changed = current.as_ref().is_some_and(|c| *c != ini.sha256);
    let untouched = match &original {
        Some(original) => current.as_ref() == Some(original),
        None => existed,
    };
    if changed && untouched {
        // the write failed or was cut off before it
        if original.is_some() {
            std::fs::remove_file(&backup)?;
        }
    } else if changed {
        kept.push(ENGINE_INI.into()); // changed since: the user's now (the original stays beside it)
    } else if existed && original.is_some() && file.is_symlink() {
        // our values went into the file the link leads to
        let options = WriteOptions {
            mode: Some(ini.mode.unwrap_or(0o644)),
            ..Default::default()
        };
        dk::fs::write_atomic(&file, Content::Bytes(&std::fs::read(&backup)?), &options)?;
        std::fs::remove_file(&backup)?;
    } else if existed && original.is_some() {
        if current.is_some() {
            chmod(&file, 0o644)?; // ours is read-only, which Windows will not replace
        }
        std::fs::rename(&backup, &file)?;
        chmod(&file, ini.mode.unwrap_or(0o644))?;
    } else if current.is_some() && !existed {
        chmod(&file, 0o644)?;
        std::fs::remove_file(&file)?;
    }
    sync_folder(&path(&dirname(&ini.path)))?;
    entry.engine_ini = None;
    Ok(())
}

/// What `refresh` did.
#[derive(Debug, Default, PartialEq)]
pub struct Refreshed {
    /// games that got new files
    pub updated: usize,
    /// games that could not (name and reason)
    pub failed: Vec<String>,
    /// games left alone: their ReShade DLL is not ours
    pub left: Vec<String>,
}

/// Bring every game's files up to a new build. Only files that are still ours are replaced, so nothing the user put
/// there is touched; a running game keeps the DLL it loaded.
pub fn refresh(
    manifest: &mut Manifest,
    sources_for: impl Fn(&Entry) -> Result<Sources, Error>,
) -> Refreshed {
    let mut done = Refreshed::default();
    let games: Vec<u64> = manifest.entries.keys().copied().collect();
    for appid in games {
        let entry = manifest.entries[&appid].clone();
        let result =
            sources_for(&entry).and_then(|sources| refresh_game(manifest, appid, &sources));
        match result {
            Ok((changed, left)) => {
                done.updated += usize::from(changed);
                if left {
                    warn!("refresh {appid}: its ReShade DLL is not ours, left alone");
                    done.left.push(entry.name);
                }
            }
            Err(e) => {
                error!("refresh {appid}: {}", e.message());
                done.failed.push(format!("{} ({})", entry.name, e.shown()));
            }
        }
    }
    done
}

/// Whether the game got new files, and whether its ReShade DLL was left alone as not ours.
fn refresh_game(
    manifest: &mut Manifest,
    appid: u64,
    sources: &Sources,
) -> Result<(bool, bool), Error> {
    let before = manifest.entries[&appid].clone();
    let mut entry = before.clone();
    let target = entry.target_dir.clone();
    let dll = format!("{}.dll", entry.api);
    let there = of_bits(of_folder(manifest, &target), entry.bits); // the folder's other entry may have put a newer one there
    let build = sources.iter().find(|(name, _)| *name == dll);
    let left = dk::fs::sha256_file(&path(&join(&target, &dll))).is_ok_and(|found| {
        !put_there(&there, &dll, &found)
            && build.is_some_and(|(_, src)| {
                dk::fs::sha256_file(src).is_ok_and(|wanted| wanted != found)
            })
    });
    let mut new = vec![];
    for (name, src) in sources {
        let recorded = entry.files.get(name).filter(|sha256| !sha256.is_empty());
        let Some(recorded) = recorded else {
            continue;
        };
        let data = std::fs::read(src)?;
        let sha256 = dk::fs::sha256(&data);
        if *recorded == sha256 && entry.replacing.is_empty() {
            continue;
        }
        if !path(&target).is_dir() {
            return Err(Error::refusal("its folder is not available"));
        }
        let found = dk::fs::sha256_file(&path(&join(&target, name))).ok();
        // the same bytes as the new build, but not ours: the user's
        let found = found.filter(|found| put_there(&there, name, found));
        if found.is_some() {
            let name = name.clone();
            new.push(NewFile {
                name,
                sha256,
                data,
                found,
            });
        }
    }
    if new.is_empty() {
        return Ok((false, left));
    }
    for file in &new {
        entry.will_write(&file.name, &file.sha256, file.found.as_deref());
    }
    if let Err(e) = manifest.record(appid, &mut entry) {
        manifest.entries.insert(appid, before);
        return Err(e);
    }
    for file in &new {
        place(&join(&target, &file.name), &file.data)?;
    }
    entry.replacing.clear();
    manifest.record(appid, &mut entry)?;
    Ok((true, left))
}

/// What an earlier run left unfinished: temp files in the folders of games set up, and games whose turn-on or turn-off
/// was cut off, which are turned off. Returns the names of those games. Call it before anything else is written there.
pub fn finish(manifest: &mut Manifest) -> Vec<String> {
    let mut names = vec![];
    if !manifest.problem.is_empty() {
        return names;
    }
    let games: Vec<u64> = manifest.entries.keys().copied().collect();
    for appid in games {
        let entry = manifest.entries[&appid].clone();
        let folder = path(&entry.target_dir);
        if !folder.is_dir() {
            continue; // an SD card that is out: at a start with it in
        }
        for name in entry.files.keys().map(String::as_str).chain([INI, PRESET]) {
            let _ = std::fs::remove_file(old_tmp(&folder.join(name)));
        }
        if let Err(e) = dk::fs::sweep_temp(&folder) {
            warn!("leftover temp files in {}: {e}", folder.display());
        }
        if let Some(wine) = &entry.wine {
            let _ = dk::fs::sweep_temp(&path(&wine.prefix).join("pfx"));
        }
        if entry.enabled_at.is_none() {
            match disable(manifest, appid) {
                Ok(_) => names.push(entry.name),
                Err(e) => warn!("{appid} is still half turned on: {}", e.message()),
            }
        }
    }
    names
}

/// Remove what we installed. Returns the files left because they changed. When the system does not let a file go or come
/// back, the game stays in the list, half off, and the next try (or the next start) goes on from there.
pub fn disable(manifest: &mut Manifest, appid: u64) -> Result<Vec<String>, Error> {
    turn_off(manifest, appid, None)
}

/// `again`: what the game is set up with right after this. In the same folder the files set aside stay so, in an entry
/// that is not on yet: `enable` goes on from it, or puts them back when it fails.
fn turn_off(
    manifest: &mut Manifest,
    appid: u64,
    again: Option<&Setup>,
) -> Result<Vec<String>, Error> {
    let Some(mut entry) = manifest.entries.get(&appid).cloned() else {
        return Ok(vec![]);
    };
    let reachable = path(&entry.target_dir).is_dir();
    if !reachable && !program_folder_deleted(&entry) {
        if !gone(&entry) {
            // an SD card taken out: forgetting the game would orphan its files
            return Err(Error::refusal(
                "the game's folder is not available (is its SD card in?); nothing was changed",
            ));
        }
        forget(manifest, appid)?; // uninstalled or deleted: nothing of ours is left there
        return Ok(vec![]);
    }
    // refused before any change: the game would write our values back when it exits
    if let Some(ini) = &entry.engine_ini
        && let Some((prefix, _)) = ini.path.rsplit_once("/pfx/drive_c/")
        && prefix_in_use(prefix)
    {
        return Err(Error::refusal(CLOSE_FOR_INI));
    }
    if let Some(wine) = &entry.wine {
        // first: refused or failed, nothing else is changed either
        if prefix_in_use(&wine.prefix) {
            return Err(Error::refusal(CLOSE_FIRST));
        }
        if dead_link(&path(&wine.prefix)) {
            return Err(Error::refusal(
                "the game's Wine prefix is not available (is its SD card in?); nothing was changed",
            ));
        }
        remove_dll_override(&wine.prefix, &wine.exe, &wine.dll)
            .map_err(|e| wrap("could not change the game's Wine settings", e))?;
        entry.wine = None;
        manifest.record(appid, &mut entry)?;
    }
    // off from here on: cut off before the end, the next start goes on (finish)
    entry.enabled_at = None;
    let _ = manifest.record(appid, &mut entry); // a full disk does not keep a game on; the save at the end tells
    let folder = path(&entry.target_dir);
    let theirs = entry.theirs.iter();
    let mut kept: Vec<String> = theirs
        .filter(|name| folder.join(name).exists())
        .filter(|name| !entry.files.contains_key(*name)) // ours since: `take_out` tells
        .filter(|name| !another_put(manifest, appid, &entry.target_dir, name))
        .cloned()
        .collect();
    let (mut files, mut backups) = (entry.files.clone(), entry.backups.clone());
    let again = again.filter(|setup| setup.target() == entry.target_dir && !backups.is_empty());
    let held = again.map(|setup| (setup, std::mem::take(&mut backups)));
    hand_over(manifest, appid, &entry, &mut files, &mut backups);
    // from here on the entry has only what is left to do: a name that is done can be a file of the user's the next time
    entry.files = files;
    entry.backups = backups.clone();
    let aside = held.iter().flat_map(|(_, held)| held.clone());
    entry.backups.extend(aside);
    let on_disk = || {
        sync_folder(&folder)?;
        if reachable && !folder.is_dir() {
            return Err(Error::refusal("not available any more")); // its card was taken out meanwhile
        }
        Ok(())
    };
    let mut failed = vec![];
    let mut done = || -> Result<(), Error> {
        let out = take_out(&entry, &mut kept, &mut failed);
        on_disk()?;
        entry.files.retain(|name, _| !out.contains(name));
        entry.replacing.retain(|name, _| !out.contains(name));
        if !backups.is_empty() {
            let _ = manifest.record(appid, &mut entry); // before the user's files are in the place of ours
        }
        let back = put_back(&folder, &backups, &mut kept, &mut failed);
        if let Err(e) = undo_engine_ini(&mut entry, &mut kept) {
            failed.push(format!("{ENGINE_INI}: {}", e.shown()));
        }
        on_disk()?;
        entry.backups.retain(|name, _| !back.contains(name));
        Ok(())
    };
    if let Err(e) = done() {
        failed.push(format!("the game's folder: {}", e.shown()));
    }
    if !failed.is_empty() {
        if let Err(e) = manifest.record(appid, &mut entry) {
            error!("disable {appid}: {}", e.message()); // the list on the disk has more to undo, not less
        }
        return Err(Error::refusal(format!(
            "ReShade is not fully turned off ({}). The game stays in the list: turn ReShade off again when its files can \
             be changed.",
            failed.join("; ")
        )));
    }
    if let Some((setup, held)) = held {
        let mut next = Entry::new(&setup.game.name, &entry.target_dir);
        next.exe = setup.exe.to_owned();
        next.api = setup.api.to_owned();
        next.bits = setup.bits;
        next.backups = held;
        // saved by `enable` before it writes a file; until then the list on disk still says how to undo the old set-up
        manifest.entries.insert(appid, next);
        return Ok(kept);
    }
    // ReShade.log stays with ReShade.ini: it is what tells why ReShade did not work, often the reason to turn it off
    manifest.entries.shift_remove(&appid);
    manifest.save()?;
    Ok(kept)
}

/// Deletes those of the entry's files that are still what we wrote. Returns the names that are done.
/// `failed`: those the system did not let go, with its reason.
fn take_out(entry: &Entry, kept: &mut Vec<String>, failed: &mut Vec<String>) -> Vec<String> {
    let mut out = vec![];
    for name in entry.files.keys() {
        let file = path(&entry.target_dir).join(name);
        let taken = || -> Result<bool, Error> {
            let Some(current) = digest(&file)? else {
                return Ok(!file.is_dir()); // a folder in its place is not ours
            };
            if entry.wrote(name, &current) {
                std::fs::remove_file(&file)?;
                return Ok(true);
            }
            Ok(entry.backups.get(name) == Some(&current)) // the game's own is back: `put_back` sees to it
        };
        match taken() {
            Ok(true) => out.push(name.clone()),
            Ok(false) => kept.push(name.clone()),
            Err(e) => failed.push(format!("{name}: {}", e.shown())),
        }
    }
    out
}

/// Puts back what was set aside, where the place is free. Returns the names that are done.
/// `failed`: those the system did not let back, with its reason.
fn put_back(
    folder: &Path,
    backups: &Files,
    kept: &mut Vec<String>,
    failed: &mut Vec<String>,
) -> Vec<String> {
    let mut back = vec![];
    for (name, sha256) in backups {
        let file = folder.join(name);
        let backup = folder.join(format!("{name}{BACKUP}"));
        let done = || -> Result<bool, Error> {
            if !there(&backup)? {
                return Ok(true);
            }
            if !there(&file)? {
                std::fs::rename(&backup, &file)?;
                return Ok(true);
            }
            let own = digest(&file)?.as_ref() == Some(sha256);
            if own {
                std::fs::remove_file(&backup)?; // the game put its own back (an update, Steam's file check)
            }
            Ok(own)
        };
        match done() {
            Ok(true) => back.push(name.clone()),
            Ok(false) => kept.push(format!("{name}{BACKUP}")),
            Err(e) => failed.push(format!("{name}{BACKUP}: {}", e.shown())),
        }
    }
    back
}

/// Whether a file that was there before this game was turned on is another entry's, so ours and not the user's.
fn another_put(manifest: &Manifest, appid: u64, target_dir: &str, name: &str) -> bool {
    let mut others = manifest.entries.iter().filter(|(id, _)| **id != appid);
    others.any(|(_, o)| o.files.contains_key(name) && same_folder(&o.target_dir, target_dir))
}

/// Files another entry for the same folder also uses (a Steam game and a shortcut to its executable) stay, and become
/// that entry's: the last one turned off removes them and puts back what was set aside. One that is half off uses none.
fn hand_over(
    manifest: &mut Manifest,
    appid: u64,
    entry: &Entry,
    files: &mut Files,
    backups: &mut Files,
) {
    let target_dir = &entry.target_dir;
    let folder = path(target_dir);
    let others = manifest.entries.iter_mut();
    let here = |e: &Entry| e.enabled_at.is_some() && same_folder(&e.target_dir, target_dir);
    for (_, other) in others.filter(|(id, e)| **id != appid && here(e)) {
        files.retain(|name, sha256| {
            let used = other.theirs.contains(name)
                || other.files.contains_key(name)
                || (other.choices.autohdr && name == PRESET);
            if !used {
                return true;
            }
            other.theirs.retain(|t| t != name);
            let file = folder.join(name);
            if backups.contains_key(name) && !lexists(&file) {
                return true; // a replacement that failed: the file set aside goes back, and the other's page tells
            }
            // the record of the file that is there now: the one before when a new build did not get written
            let found = dk::fs::sha256_file(&file).ok();
            if let Some(ours) = found.filter(|found| entry.wrote(name, found)) {
                other.files.insert(name.clone(), ours);
            } else if !other.files.contains_key(name) {
                other.files.insert(name.clone(), sha256.clone());
            }
            if let Some(aside) = backups.shift_remove(name) {
                other.backups.entry(name.clone()).or_insert(aside);
            }
            false
        });
        // the rest: another ReShade stays aside while the other's DLL is there, whatever its API; the compiler while the
        // other uses ours
        let dll = format!("{}.dll", other.api);
        let compiler = other.files.contains_key(COMPILER);
        backups.retain(|name, sha256| {
            let used = match name.as_str() {
                COMPILER if !compiler => return true,
                COMPILER => COMPILER,
                _ => &dll,
            };
            if !lexists(&folder.join(used)) {
                return true;
            }
            let aside = other.backups.entry(name.clone());
            aside.or_insert_with(|| sha256.clone());
            false
        });
    }
}

/// The game's folder: target_dir without the executable's subfolders.
fn install_dir_of(entry: &Entry) -> String {
    let exe = entry.exe.replace('\\', "/");
    let folders = dirname(&exe);
    let folders = folders.split('/').filter(|part| !part.is_empty());
    folders.fold(entry.target_dir.clone(), |folder, _| dirname(&folder))
}

/// Whether the game's folder is gone for good (uninstalled, moved, deleted) rather than out of reach: the folder that
/// held it is still there, which a library on an SD card taken out is not. A link that leads nowhere is out of reach,
/// and so is a game in what can be the empty mount point of a drive.
fn gone(entry: &Entry) -> bool {
    let install_dir = path(&install_dir_of(entry));
    let Some(parent) = install_dir.parent() else {
        return false;
    };
    let Ok(mut others) = std::fs::read_dir(parent) else {
        return false;
    };
    if lexists(&install_dir) {
        return false;
    }
    others.next().is_some() || !may_be_mount_point(parent)
}

/// Whether an empty folder can be what a drive that is not mounted leaves behind: not in the user's home, not a Steam
/// library's `common`, and not on a drive that is mounted.
// shortcut: a drive mounted inside the home folder counts as an ordinary folder, read /etc/fstab when somebody has one
fn may_be_mount_point(folder: &Path) -> bool {
    let real = dk::fs::realpath(folder);
    let in_home = home().is_some_and(|home| real.starts_with(dk::fs::realpath(&home)));
    // /home, /var and /run are often mounts of the system's own, a drive is one below them
    let below = |f: &&Path| **f == *real || f.components().count() > 2;
    let mounted = |f: &Path| f.parent().is_some_and(|up| device(up) != device(f));
    !in_home && !real.ends_with("steamapps/common") && !real.ancestors().filter(below).any(mounted)
}

fn home() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(home) = crate::tests::HOME.with_borrow(Clone::clone) {
        return Some(home);
    }
    dk::user_home().ok()
}

/// The file system a folder is on.
#[cfg(unix)]
fn device(folder: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(folder).ok().map(|meta| meta.dev())
}

#[cfg(not(unix))]
fn device(_: &Path) -> Option<u64> {
    None
}

/// Whether the program's folder was deleted from a game that is still there: nothing of ours is left in it.
fn program_folder_deleted(entry: &Entry) -> bool {
    let install_dir = path(&install_dir_of(entry));
    let target = path(&entry.target_dir);
    let folders = target.ancestors().take_while(|f| **f != *install_dir);
    let first = folders.filter(|f| !f.is_dir()).last();
    install_dir.is_dir() && first.is_some_and(|f| !lexists(f)) // a link that leads nowhere is out of reach
}

/// Drop a game whose folder is gone. Its Wine setting goes too when its prefix is still there and free. Another entry
/// for that folder gets its records: the folder may have moved with that game.
fn forget(manifest: &mut Manifest, appid: u64) -> Result<(), Error> {
    if let Some(entry) = manifest.entries.shift_remove(&appid) {
        let others = manifest.entries.values_mut();
        for other in others.filter(|o| same_folder(&o.target_dir, &entry.target_dir)) {
            other.take_over(&entry);
        }
        if let Some(wine) = entry.wine
            && !prefix_in_use(&wine.prefix)
        {
            let _ = remove_dll_override(&wine.prefix, &wine.exe, &wine.dll);
        }
    }
    manifest.save()
}

/// Games whose folder is gone, checked against the library: one moved to another library is followed there, one no
/// longer in the library is forgotten; a game on an SD card that is out stays as it is. Returns what changed.
pub fn follow_moved(
    manifest: &mut Manifest,
    games: &[Game],
    steam_root: &Path,
) -> Result<Vec<String>, Error> {
    let mut changed = vec![];
    let known: Vec<u64> = manifest.entries.keys().copied().collect();
    for appid in known {
        let Some(entry) = manifest.entries.get(&appid).cloned() else {
            continue; // forgotten below
        };
        if path(&entry.target_dir).is_dir() {
            continue;
        }
        let name = entry.name.clone();
        let Some(game) = games.iter().find(|g| g.appid == appid) else {
            if gone(&entry) {
                forget(manifest, appid)?;
                changed.push(format!("{name} is no longer installed"));
            }
            continue;
        };
        let exe = join(&game.install_dir, &entry.exe);
        if !path(&exe).is_file() {
            continue;
        }
        // a shortcut to the program leads nowhere now; its records go to this game, unless the old folder is only out
        // of reach and this is a second copy, without the shortcut's DLL
        let moved = gone(&entry);
        let went_along = |e: &Entry| {
            let dll = format!("{}.dll", e.api);
            let found = dk::fs::sha256_file(&path(&dirname(&exe)).join(&dll));
            found.is_ok_and(|found| e.wrote(&dll, &found))
        };
        let shares = |(id, e): (&u64, &Entry)| {
            let other = !games.iter().any(|g| g.appid == *id) && *id != appid;
            let shares = other && same_folder(&e.target_dir, &entry.target_dir);
            (shares && (moved || went_along(e))).then(|| (*id, e.name.clone()))
        };
        let shortcuts: Vec<_> = manifest.entries.iter().filter_map(shares).collect();
        for (id, name) in shortcuts {
            forget(manifest, id)?;
            changed.push(format!("{name} is no longer installed"));
        }
        let mut entry = manifest.entries[&appid].clone();
        entry.target_dir = dirname(&exe);
        if let Some(wine) = &mut entry.wine
            && !path(&wine.prefix).is_dir()
        {
            // the prefix moved too, with our setting in it
            wine.prefix = wine_prefix(game, steam_root);
        }
        entry.wine = entry.wine.filter(|wine| !wine.prefix.is_empty());
        let marker = format!("compatdata/{appid}/");
        if let Some(ini) = &mut entry.engine_ini
            && !path(&ini.path).is_file()
            && let Some((_, rest)) = ini.path.split_once(&marker)
        {
            // in the prefix that moved
            let prefix = wine_prefix(game, steam_root);
            if !prefix.is_empty() {
                ini.path = join(&prefix, rest);
            }
        }
        let target = entry.target_dir.clone();
        manifest.record(appid, &mut entry)?;
        changed.push(format!("{name} moved to {}", paths::shown(&target)));
    }
    Ok(changed)
}

/// When a file was written, in seconds since 1970.
pub fn mtime(path: &Path) -> Option<f64> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(meta.mtime() as f64 + meta.mtime_nsec() as f64 * 1e-9)
    }
    #[cfg(not(unix))]
    {
        let since = meta
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        Some(since.as_secs() as f64 + f64::from(since.subsec_nanos()) * 1e-9)
    }
}

/// Whether ReShade wrote its log in the game folder after `since` (epoch s): the proof it ran.
pub fn loaded_since(target_dir: &str, since: f64) -> bool {
    mtime(&path(target_dir).join(LOG)).is_some_and(|m| m >= since - 2.0)
}

#[cfg(test)]
mod tests;
