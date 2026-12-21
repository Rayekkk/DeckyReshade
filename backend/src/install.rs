// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! Putting ReShade next to a game and taking it away again (reshade_install.py).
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
//!
//! The manifest's entries stay the JSON Python wrote (key order included), so either version reads the other's.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use dk::Error;
use dk::fs::{Content, WriteOptions};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::games::{APIS, Game};
use crate::values;

pub const COMPILER: &str = "d3dcompiler_47.dll";
pub const INI: &str = "ReShade.ini";
pub const PRESET: &str = "ReShadePreset.ini";
pub const LOG: &str = "ReShade.log";
const ENGINE_INI: &str = "Engine.ini";
/// a file set aside while ours is in its place: the game's own compiler or another ReShade
const BACKUP: &str = ".deckyreshade-backup";
/// the temp files of 1.x, and of copy2
const OLD_TMP: &str = ".reshade-tmp";
/// the prefix's HKEY_CURRENT_USER
const REGISTRY: &str = "user.reg";
const WINE_OVERRIDE: &str = "native,builtin";
/// APIs Wine would otherwise take from itself (checked on Proton 9 and 11)
pub const WINE_APIS: [&str; 2] = ["opengl32", "d3d10"];
/// read of a DLL to tell whether it is a ReShade (one is about 5 MB)
const MAX_DLL: u64 = 64 << 20;
const CLOSE_FIRST: &str = "close the game first: Wine writes its settings back when it exits";

static EXE_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_ .+()-]+\.exe\z").unwrap());
/// An element of a list in ReShade.ini as it is written there: ",," is a comma inside it. ReShade drops empty ones.
static INI_ELEMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?:[^,]|,,)+").unwrap());

pub fn error(message: impl Into<String>) -> Error {
    Error::new("InstallError", message)
}

fn key_error(key: &str) -> Error {
    Error::new("KeyError", values::quoted(key))
}

fn s(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `os.path.join(a, b)` of text paths.
pub fn join(a: &str, b: &str) -> String {
    if b.starts_with('/') || a.is_empty() {
        b.to_owned()
    } else if a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

/// `os.path.dirname`.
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

/// `os.path.basename`.
pub fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn lexists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn text_field<'a>(entry: &'a Map<String, Value>, key: &str) -> Result<&'a str, Error> {
    entry
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| key_error(key))
}

/// dk_fs's validate hook: app id -> an entry with the fields everything here relies on.
fn check_manifest(data: &Value) -> Result<(), String> {
    dk::json::require_object(data)?;
    let strings =
        |v: &Value, keys: &[&str]| keys.iter().all(|k| v.get(*k).is_some_and(Value::is_string));
    let string_map = |v: &Value| {
        v.as_object()
            .is_some_and(|m| m.values().all(Value::is_string))
    };
    for (appid, e) in data.as_object().expect("checked") {
        let good = !appid.is_empty()
            && appid.bytes().all(|b| b.is_ascii_digit())
            && e.is_object()
            && strings(e, &["name", "target_dir", "exe", "api"])
            && e.get("bits").is_some_and(|b| b.is_i64() || b.is_u64())
            && e.get("files").is_some_and(string_map)
            && e.get("wine")
                .is_none_or(|w| strings(w, &["prefix", "exe", "dll"]))
            && e.get("backups").is_none_or(string_map)
            && e.get("engine_ini")
                .is_none_or(|i| strings(i, &["path", "sha256"]));
        if !good {
            return Err(format!(
                "entry {} is not a game set up by this plugin",
                values::quoted(appid)
            ));
        }
    }
    Ok(())
}

/// `str(int(digits))`.
fn canonical(digits: &str) -> String {
    match digits.trim_start_matches('0') {
        "" => "0".into(),
        rest => rest.into(),
    }
}

/// appid -> {name, target_dir, exe, api, bits, files: {name: sha256}, wine?: {prefix, exe, dll}, backups?: {name:
/// sha256 of the file set aside}, engine_ini?: {path, existed, mode, sha256}, theirs?: `[names]`,
/// replacing?: {name: sha256 before the write under way}}
///
/// It is the only record of what the plugin put into game folders. A damaged file comes back from its last-good
/// copy; when that is impossible (or the file cannot be read) `problem` says why and nothing is saved over it.
#[derive(Clone)]
pub struct Manifest {
    path: PathBuf,
    /// Keyed by the app id's digits, in the order Python's dict keeps.
    pub entries: Map<String, Value>,
    pub problem: String,
    pub recovered: String,
}

impl Manifest {
    pub fn open(path: PathBuf) -> Self {
        let mut manifest = Self {
            path,
            entries: Map::new(),
            problem: String::new(),
            recovered: String::new(),
        };
        let options = dk::fs::Json {
            validate: Some(&check_manifest),
            ..Default::default()
        };
        let loaded = match dk::fs::load_json(&manifest.path, json!({}), &options) {
            Ok(loaded) => loaded,
            Err(e) => {
                manifest.problem = format!(
                    "The list of games set up could not be read ({}).",
                    e.shown()
                );
                return manifest;
            }
        };
        use dk::fs::Status;
        if loaded.status == Status::Lost {
            manifest.problem =
                "The list of games set up is damaged, so no game can be changed. It is kept as it \
                                is; the Decky log has the details."
                    .into();
        }
        if matches!(loaded.status, Status::Lost | Status::Recovered) {
            manifest.recovered = loaded.detail;
        }
        if let Value::Object(map) = loaded.value {
            for (k, v) in map {
                manifest.entries.insert(canonical(&k), v);
            }
        }
        manifest
    }

    pub fn save(&self) -> Result<(), Error> {
        if !self.problem.is_empty() {
            return Err(error(self.problem.clone()));
        }
        dk::fs::write_json(
            &self.path,
            &Value::Object(self.entries.clone()),
            &Default::default(),
        )?;
        Ok(())
    }

    /// `entries.get(appid)` for a value the panel sent: its key (`TypeError` for a list or dict).
    pub fn key(&self, appid: &Value) -> Result<Option<String>, Error> {
        Ok(values::key(appid)?.filter(|k| self.entries.contains_key(k)))
    }

    pub fn entry(&self, key: &str) -> Option<&Map<String, Value>> {
        self.entries.get(key).and_then(Value::as_object)
    }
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
    entry: Option<&Map<String, Value>>,
    set_up_there: &[Map<String, Value>],
    build: &Path,
) -> Vec<Value> {
    let set_up = entry.and_then(|e| e.get("api")).and_then(Value::as_str);
    let mut current = None;
    let mut found = vec![];
    for api in APIS {
        let path = Path::new(folder).join(format!("{api}.dll"));
        if set_up.is_some_and(|a| a != api) || !path.is_file() {
            continue;
        }
        let Ok(digest) = dk::fs::sha256_file(&path) else {
            continue;
        };
        let current = current.get_or_insert_with(|| dk::fs::sha256_file(build).ok());
        if current.as_ref() == Some(&digest)
            || put_there(set_up_there, &format!("{api}.dll"), &digest)
        {
            continue;
        }
        let version = reshade_version(&path);
        if set_up.is_some() || version.is_some() {
            found.push(json!({"api": api, "reshade": version.is_some(), "version": version.unwrap_or_default()}));
        }
    }
    found
}

/// Every game set up in that folder: a Steam game and a shortcut to its executable share their files.
pub fn of_folder(manifest: &Manifest, folder: &str) -> Vec<Map<String, Value>> {
    let entries = manifest.entries.values().filter_map(Value::as_object);
    let here =
        |e: &&Map<String, Value>| e.get("target_dir").and_then(Value::as_str) == Some(folder);
    entries.filter(here).cloned().collect()
}

/// Those of them for a program of the same bitness: the others' files do not work in it.
fn of_bits(mut there: Vec<Map<String, Value>>, bits: &Value) -> Vec<Map<String, Value>> {
    there.retain(|e| e.get("bits") == Some(bits));
    there
}

/// Whether one of them put this file there.
fn put_there(set_up_there: &[Map<String, Value>], name: &str, digest: &str) -> bool {
    set_up_there.iter().any(|e| ours(e, name, digest))
}

/// Whether another file in the place of ReShade's DLL may be set aside for it: only a ReShade, when the user asks for
/// it, with no different file set aside before.
fn may_set_aside(
    target: &str,
    dll: &str,
    digest: &str,
    there: &[Map<String, Value>],
    replace: bool,
) -> Result<(), Error> {
    let path = join(target, dll);
    if put_there(there, dll, digest) {
        return Err(error(format!(
            "{dll} in this folder is for another game entry, whose program has another bitness; turn ReShade off there \
             first"
        )));
    }
    if reshade_version(Path::new(&path)).is_none() {
        return Err(error(format!(
            "{dll} already exists in the game folder and is not ours (another ReShade or a mod?); leaving it alone"
        )));
    }
    if !replace {
        return Err(error(format!(
            "{dll} in the game folder is a ReShade that DeckyReshade did not put there; leaving it alone. The game's \
             page has a button that replaces it (if you do not see it, turn ReShade off here first)."
        )));
    }
    backup_free(&path, dll, digest)
}

/// Refuses when a different file was set aside under that name before.
fn backup_free(path: &str, name: &str, digest: &str) -> Result<(), Error> {
    let backup = PathBuf::from(with_suffix(path, BACKUP));
    if !lexists(&backup) || dk::fs::sha256_file(&backup).is_ok_and(|b| b == digest) {
        return Ok(());
    }
    Err(error(format!(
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
    let Ok(digest) = dk::fs::sha256_file(Path::new(&join(target, &dll))) else {
        return Ok(()); // nothing there, or a dangling link
    };
    let there = of_folder(manifest, target);
    // this game's own file goes when it is turned off, unless the folder's other entry has it in use for another bitness
    let key = appid.to_string();
    let own = manifest.entry(&key).is_some_and(|e| {
        e.get("target_dir").and_then(Value::as_str) == Some(target) && ours(e, &dll, &digest)
    });
    let stays = manifest.entries.iter().any(|(k, e)| {
        let listed = e.get("theirs").and_then(Value::as_array);
        *k != key
            && e.get("target_dir").and_then(Value::as_str) == Some(target)
            && e.get("bits") != Some(&json!(bits))
            && (e.get("files").and_then(|f| f.get(&dll)).is_some()
                || listed.is_some_and(|t| t.contains(&json!(dll))))
    });
    if own && !stays {
        return Ok(());
    }
    if put_there(&of_bits(there.clone(), &json!(bits)), &dll, &digest)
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

/// What the user pastes into a game's launch options when they manage them (Settings → Use launch options). n,b also
/// for the compiler: when our DLL is gone but the option stays, Wine falls back to its own.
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
    libraries.push(s(&steam_root.join("steamapps")));
    for steamapps in libraries {
        let path = join(&join(&steamapps, "compatdata"), &game.appid.to_string());
        if Path::new(&path).join("pfx").join(REGISTRY).is_file() {
            return path;
        }
    }
    String::new()
}

/// Whether a process runs in the prefix (the game, its launcher, a wineserver still closing). Wine keeps the registry
/// in memory and writes it back on exit, so a change made meanwhile would be lost.
pub fn prefix_in_use(prefix: &str) -> bool {
    let real = dk::fs::realpath(&std::path::absolute(prefix).unwrap_or_else(|_| prefix.into()));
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
                #[cfg(unix)]
                let value = PathBuf::from(
                    <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(value),
                );
                #[cfg(not(unix))]
                let value = PathBuf::from(String::from_utf8_lossy(value).into_owned());
                let path = dk::fs::realpath(&std::path::absolute(&value).unwrap_or(value));
                if path == real || path == with_pfx {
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
    Path::new(prefix).join("pfx").join(REGISTRY)
}

/// The registry's lines as bytes, split at "\n" (Python's surrogateescape keeps every byte).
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
fn set_dll_override(prefix: &str, exe: &str, dll: &str) -> Result<bool, Error> {
    if !EXE_NAME.is_match(exe) {
        // Wine would escape other characters in the key
        return Err(error(format!(
            "the executable's name ({exe}) is not one the plugin can set Wine up for; turn on \"Use launch \
             options\" in Settings instead"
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
                return Err(error(format!(
                    "this game already has its own Wine setting for {dll}; leaving it alone. Turn on \"Use launch \
                     options\" in Settings instead"
                )));
            }
            lines.insert(end, value);
        }
    }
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
    let mut lines = values::lines(text.as_bytes());
    let general = |l: &String| values::strip(l).to_uppercase() == "[GENERAL]";
    if !lines.iter().any(general) {
        // before the keys are read: those above every section are in it from now on
        lines.splice(0..0, ["[GENERAL]".to_owned(), String::new()]);
    }
    let (mut section, mut seen) = (String::new(), vec![]);
    for line in lines.iter_mut() {
        let stripped = values::strip(line);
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

/// An INI text with values ({section: {key: value}}) set: an existing key gets the value, a missing one goes at the
/// top of its section, a missing section at the end; everything else stays. Sections and keys match without case.
fn with_values(text: &str, values: &Map<String, Value>) -> String {
    let mut lines = values::lines(text.as_bytes());
    for (section, keys) in values {
        let wanted = format!("[{section}]").to_lowercase();
        let pairs: Vec<(String, String)> = match keys {
            Value::Object(keys) => keys
                .iter()
                .map(|(k, v)| (k.clone(), values::str_of(v)))
                .collect(),
            _ => vec![], // shortcut: a list saved by Python always has a map here
        };
        let Some(start) = lines
            .iter()
            .position(|l| values::strip(l).to_lowercase() == wanted)
        else {
            while lines.last().is_some_and(|l| values::strip(l).is_empty()) {
                lines.pop();
            }
            if !lines.is_empty() {
                lines.push(String::new());
            }
            lines.push(format!("[{section}]"));
            lines.extend(pairs.iter().map(|(k, v)| format!("{k}={v}")));
            continue;
        };
        for (key, value) in pairs {
            let end = (start + 1..lines.len())
                .find(|i| values::strip(&lines[*i]).starts_with('['))
                .unwrap_or(lines.len());
            let at = (start + 1..end).find(|i| {
                let stripped = values::strip(&lines[*i]);
                let name = stripped.split_once('=').map_or(stripped, |(k, _)| k);
                values::strip(name).to_lowercase() == key.to_lowercase()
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
    let values = json!({"HDR": {"EnableHDR": "1"}});
    with_values(text, values.as_object().expect("an object"))
}

/// The Unreal Engine project a game is: the folder holding the exe's Binaries, or the one folder beside Engine with
/// Binaries and Content; "" when unclear.
pub fn unreal_project(install_dir: &str, exe: &str) -> String {
    let exe = exe.replace('\\', "/");
    let parts: Vec<&str> = exe.split('/').collect();
    if parts[1..].contains(&"Binaries") {
        let at = parts.iter().position(|p| *p == "Binaries").expect("found");
        // Python's parts[at - 1]: the last one when Binaries is the first part
        let before = if at == 0 {
            parts[parts.len() - 1]
        } else {
            parts[at - 1]
        };
        if before.to_lowercase() != "engine" {
            return before.to_owned();
        }
    }
    let Ok(list) = std::fs::read_dir(install_dir) else {
        return String::new();
    };
    let mut names: Vec<String> = list
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    let found: Vec<String> = names
        .into_iter()
        .filter(|n| {
            let dir = Path::new(install_dir).join(n);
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
        if Path::new(&folder).is_dir() {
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
fn copy2(src: &Path, dst: &Path) -> Result<(), Error> {
    let tmp = PathBuf::from(with_suffix(&s(dst), OLD_TMP));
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

/// Text decoded as Python's codecs with errors="replace": "utf-16" (its BOM gives the byte order), "utf-8-sig", "utf-8".
fn decode(data: &[u8], encoding: &str) -> String {
    match encoding {
        "utf-16" => {
            let big = data.starts_with(b"\xfe\xff");
            let body = &data[2..];
            let units = body.chunks(2).filter(|c| c.len() == 2).map(|c| match big {
                true => u16::from_be_bytes([c[0], c[1]]),
                false => u16::from_le_bytes([c[0], c[1]]),
            });
            let mut text: String = char::decode_utf16(units)
                .map(|c| c.unwrap_or('\u{fffd}'))
                .collect();
            if body.len() % 2 == 1 {
                text.push('\u{fffd}'); // a truncated last unit
            }
            text
        }
        "utf-8-sig" => String::from_utf8_lossy(&data[3..]).into_owned(),
        _ => String::from_utf8_lossy(data).into_owned(),
    }
}

/// Python's `text.encode(encoding)`: "utf-16" writes a BOM and little-endian units (the machine's order).
fn encode(text: &str, encoding: &str) -> Vec<u8> {
    match encoding {
        "utf-16" => {
            let mut out = vec![0xff, 0xfe];
            for unit in text.encode_utf16() {
                out.extend(unit.to_le_bytes());
            }
            out
        }
        "utf-8-sig" => [b"\xef\xbb\xbf".as_slice(), text.as_bytes()].concat(),
        _ => text.as_bytes().to_vec(),
    }
}

fn with_suffix(path: &str, suffix: &str) -> String {
    format!("{path}{suffix}")
}

/// Puts a DLL or add-on into a game folder: a copy, not a hard link (a tool overwriting one game's dxgi.dll in place must
/// not change every other game), whole or not there at all. A link of that name goes, never the file it leads to; the
/// folder itself may be a link (a game moved to another drive).
fn place(dst: &str, data: &[u8]) -> Result<(), Error> {
    if Path::new(dst).is_symlink() {
        std::fs::remove_file(dst)?;
    }
    let folder = PathBuf::from(dirname(dst));
    let folder = dk::fs::realpath(&std::path::absolute(&folder).unwrap_or(folder));
    let options = WriteOptions {
        mode: Some(0o644),
        no_links: Some(true),
        ..Default::default()
    };
    dk::fs::write_atomic(&folder.join(basename(dst)), Content::Bytes(data), &options)?;
    Ok(())
}

/// A text as Windows programs keep it.
fn crlf(text: &str) -> Vec<u8> {
    text.replace('\n', "\r\n").into_bytes()
}

/// Writes one of the user's text files (a linked one where it leads to).
fn write_text(dst: &str, data: &[u8]) -> Result<(), Error> {
    dk::fs::write_atomic(Path::new(dst), Content::Bytes(data), &Default::default())?;
    Ok(())
}

/// A first ReShadePreset.ini for AutoHDR games, with Pumbo's AdvancedAutoHDR switched on.
pub fn autohdr_preset() -> String {
    let techniques = "AdvancedAutoHDR@AdvancedAutoHDR.fx";
    format!("Techniques={techniques}\nTechniqueSorting={techniques}\n")
}

/// The entry Python shares with the manifest: written back whenever Python's would show there.
struct Shared<'a> {
    manifest: &'a mut Manifest,
    key: String,
    entry: Map<String, Value>,
    stored: bool,
}

impl Shared<'_> {
    fn sync(&mut self) {
        if self.stored {
            self.manifest
                .entries
                .insert(self.key.clone(), Value::Object(self.entry.clone()));
        }
    }

    /// `manifest.entries[appid] = entry`.
    fn store(&mut self) {
        self.stored = true;
        self.sync();
    }

    fn save(&mut self) -> Result<(), Error> {
        self.sync();
        self.manifest.save()
    }
}

/// Records files about to be written; `replacing` keeps the hash of one replaced until the write is done.
fn record<'a>(entry: &mut Map<String, Value>, new: impl IntoIterator<Item = (&'a str, &'a str)>) {
    // taken out of their place, which stays: the list keeps the order 1.x wrote
    let mut part = |key: &str| match entry.get_mut(key).map(Value::take) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let (mut files, mut replacing) = (part("files"), part("replacing"));
    for (name, digest) in new {
        if let Some(old) = files.insert(name.into(), json!(digest))
            && old != json!(digest)
        {
            replacing.insert(name.into(), old);
        }
    }
    entry.insert("files".into(), Value::Object(files));
    if !replacing.is_empty() {
        entry.insert("replacing".into(), Value::Object(replacing));
    }
}

/// Engine.ini to change: its path and the values to set.
pub struct EngineIni {
    pub path: String,
    pub values: Map<String, Value>,
}

/// What enable puts into a game.
pub struct Setup<'a> {
    pub game: &'a Game,
    pub exe: &'a str,
    pub api: &'a str,
    pub bits: u32,
    /// {name in the game folder: file}, in Python's order
    pub sources: Vec<(String, String)>,
    pub shaders_dir: &'a str,
    /// the game's Proton prefix when the API needs a Wine DLL override there
    pub prefix: &'a str,
    /// ReShadePreset.ini to start with when the game has none
    pub preset: Option<String>,
    /// AutoHDR is on (its switch in ReShade.ini)
    pub hdr: bool,
    /// more ReShade.ini values (a RenoDX mod's), when given
    pub settings: Option<Map<String, Value>>,
    pub engine_ini: Option<EngineIni>,
    /// the user asked for it: another ReShade in the place of ours is set aside
    pub replace: bool,
    /// what the record also keeps: the choices made in the panel
    pub choices: Map<String, Value>,
}

/// Whether a file with this hash is one we wrote: the last one, or the one before when a write was cut off.
fn ours(entry: &Map<String, Value>, name: &str, digest: &str) -> bool {
    ["files", "replacing"].iter().any(|k| {
        let recorded = entry.get(*k).and_then(|f| f.get(name));
        recorded.and_then(Value::as_str) == Some(digest)
    })
}

fn wrap(what: &str, e: Error) -> Error {
    match e.is_os() {
        true => error(format!("{what} ({})", e.shown())),
        false => e,
    }
}

/// Install ReShade for one game; when that fails, a game that was off is left as it was, and one whose file was already
/// being set aside is turned off, which puts it back.
pub fn enable(manifest: &mut Manifest, setup: &Setup) -> Result<(), Error> {
    let key = setup.game.appid.to_string();
    let on = |m: &Manifest| {
        m.entry(&key)
            .is_some_and(|e| e.get("enabled_at").is_some_and(values::truthy))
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
        && manifest.entry(&key).is_some()
        && let Err(e) = disable(manifest, &json!(setup.game.appid))
    {
        error!("enable {key}: not all undone, the next start tries again: {e}");
    }
    result
}

/// Turn a game off and on again with other choices. What was set aside in its folder stays so (the user has not turned
/// ReShade off there); when this fails, the game is off and has it back, unless it was refused before any change.
pub fn set_up_again(manifest: &mut Manifest, setup: &Setup, build: &Path) -> Result<(), Error> {
    let appid = setup.game.appid;
    let target = dirname(&join(&setup.game.install_dir, setup.exe));
    let (api, bits, replace) = (setup.api, setup.bits, setup.replace);
    check_dll(manifest, appid, &target, api, bits, build, replace)?;
    turn_off(manifest, &json!(appid), Some((setup, &target)))?;
    enable(manifest, setup)
}

fn turn_on(manifest: &mut Manifest, setup: &Setup) -> Result<(), Error> {
    let key = setup.game.appid.to_string();
    let target = dirname(&join(&setup.game.install_dir, setup.exe));
    let old = manifest.entry(&key).cloned();
    if let Some(old) = old.as_ref().filter(|o| !o.is_empty())
        && (old.get("target_dir") != Some(&json!(target))
            || old.get("api") != Some(&json!(setup.api)))
    {
        return Err(error(
            "ReShade is set up for another executable or API here; turn it off first",
        ));
    }
    let known = old.clone().unwrap_or_default();
    // read once: what is recorded is the hash of the very bytes written, also when the file is replaced meanwhile
    let mut want: Vec<(String, String, Vec<u8>)> = vec![];
    for (name, src) in &setup.sources {
        let data = std::fs::read(src)?;
        want.push((name.clone(), dk::fs::sha256(&data), data));
    }
    // the game's own compiler, too old for ReShade, or another ReShade: kept beside ours and put back on removal
    let mut set_aside = vec![];
    let dll = format!("{}.dll", setup.api);
    let there = of_folder(manifest, &target);
    let same_bits = of_bits(there.clone(), &json!(setup.bits));
    let (mut keep, mut theirs) = (vec![], vec![]);
    for (name, digest_wanted, data) in want {
        let path = Path::new(&target).join(&name);
        if !lexists(&path) {
            keep.push((name, digest_wanted, data));
            continue;
        }
        let digest = dk::fs::sha256_file(&path).ok(); // None: a dangling link left by another ReShade tool
        let recorded = known.get("files").and_then(|f| f.get(&name)).is_some();
        match &digest {
            None if !recorded => {
                keep.push((name, digest_wanted, data));
                continue;
            }
            Some(digest) if ours(&known, &name, digest) => {
                keep.push((name, digest_wanted, data));
                continue;
            }
            Some(digest) if *digest == digest_wanted => {
                theirs.push(name); // there before us: it works, and stays when the game is turned off
                continue;
            }
            Some(digest) if put_there(&same_bits, &name, digest) => {
                keep.push((name, digest_wanted, data)); // an older build of ours, from the folder's other entry
                continue;
            }
            _ => {}
        }
        if name == COMPILER && digest.is_some() {
            if sm51(&path)? {
                continue; // the game's own compiler works for ReShade too
            }
            set_aside.push((name.clone(), digest.unwrap_or_default()));
            keep.push((name, digest_wanted, data));
            continue;
        }
        if name == dll
            && let Some(digest) = digest
        {
            may_set_aside(&target, &name, &digest, &there, setup.replace)?;
            if known
                .get("theirs")
                .and_then(Value::as_array)
                .is_some_and(|t| t.contains(&json!(name)))
            {
                theirs.push(name.clone()); // until it is set aside
            }
            set_aside.push((name.clone(), digest));
            keep.push((name, digest_wanted, data));
            continue;
        }
        return Err(error(format!(
            "{name} already exists in the game folder and is not ours (another ReShade or a mod?); leaving it alone"
        )));
    }
    let want = keep;

    let stored = old.is_some();
    let entry = match old.filter(|o| !o.is_empty()) {
        Some(old) => old,
        None => {
            let fresh = json!({"name": setup.game.name, "target_dir": target, "files": {}});
            fresh.as_object().cloned().expect("an object")
        }
    };
    let mut shared = Shared {
        manifest,
        key,
        entry,
        stored,
    };
    shared.entry.insert("exe".into(), json!(setup.exe));
    shared.entry.insert("api".into(), json!(setup.api));
    shared.entry.insert("bits".into(), json!(setup.bits));
    if !theirs.is_empty() {
        shared.entry.insert("theirs".into(), json!(theirs));
    }
    shared.sync();
    if !setup.prefix.is_empty() && !shared.entry.get("wine").is_some_and(values::truthy) {
        if prefix_in_use(setup.prefix) {
            return Err(error(CLOSE_FIRST));
        }
        let name = basename(setup.exe);
        let added = set_dll_override(setup.prefix, name, setup.api)
            .map_err(|e| wrap("could not change the game's Wine settings", e))?;
        if added {
            // recorded before any file is copied, so a failure later can still be undone
            shared.entry.insert(
                "wine".into(),
                json!({"prefix": setup.prefix, "exe": name, "dll": setup.api}),
            );
            shared.store();
            shared.save()?;
        }
    }
    let copied = (|| -> Result<(), Error> {
        for (name, aside) in &set_aside {
            let path = join(&target, name);
            let backup = with_suffix(&path, BACKUP);
            backup_free(&path, name, aside)?;
            // recorded first: put back on removal even if the plugin stops right after the move
            let backups = shared
                .entry
                .entry("backups")
                .or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(backups) = backups {
                backups.insert(name.clone(), json!(aside));
            }
            if let Some(Value::Array(theirs)) = shared.entry.get_mut("theirs") {
                theirs.retain(|t| t != name);
            }
            shared.entry.shift_remove("enabled_at"); // also in a game that was on: cut off here, finish puts it back
            shared.store();
            shared.save()?;
            std::fs::rename(&path, &backup)?;
        }
        record(
            &mut shared.entry,
            want.iter().map(|(n, d, _)| (n.as_str(), d.as_str())),
        );
        shared.store();
        shared.save()?; // before the first file exists, so a crash can still be undone
        for (name, _, data) in &want {
            place(&join(&target, name), data)?;
        }
        shared.entry.shift_remove("replacing");
        let ini = join(&target, INI);
        let text = match Path::new(&ini).exists() {
            true => {
                let data = std::fs::read(&ini)?;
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
        if setup.hdr {
            updated = with_hdr(&updated);
        }
        if let Some(settings) = setup.settings.as_ref().filter(|s| !s.is_empty()) {
            updated = with_values(&updated, settings);
        }
        if text
            .as_ref()
            .is_none_or(|t| updated.replace("\r\n", "\n") != t.replace("\r\n", "\n"))
        {
            write_text(&ini, &crlf(&updated))?;
        }
        let preset_path = join(&target, PRESET);
        if let Some(preset) = setup.preset.as_ref().filter(|p| !p.is_empty())
            && !Path::new(&preset_path).exists()
        {
            // recorded like a DLL: turning the feature off removes it again, unless the user's edits made it theirs
            let data = crlf(preset);
            record(
                &mut shared.entry,
                [(PRESET, dk::fs::sha256(&data).as_str())],
            );
            shared.save()?;
            write_text(&preset_path, &data)?;
        }
        Ok(())
    })();
    copied.map_err(|e| wrap("could not write to the game folder", e))?;
    if let Some(engine_ini) = &setup.engine_ini
        && !shared.entry.get("engine_ini").is_some_and(values::truthy)
    {
        shared.store();
        set_engine_ini(&mut shared, &engine_ini.path, &engine_ini.values)
            .map_err(|e| wrap("could not change the game's Engine.ini", e))?;
    }
    shared
        .entry
        .insert("enabled_at".into(), json!(dk::time::now_iso()));
    for (k, v) in &setup.choices {
        shared.entry.insert(k.clone(), v.clone());
    }
    shared.store();
    shared.save()
}

/// Our values in the game's Engine.ini, the file then read-only as the RenoDX list asks (the game would write it
/// back); the original set aside beside it, recorded before anything changes.
fn set_engine_ini(
    shared: &mut Shared,
    path: &str,
    values: &Map<String, Value>,
) -> Result<(), Error> {
    let (data, mode) = match std::fs::read(path) {
        Ok(data) => {
            let mode = mode_of(Path::new(path))?;
            (Some(data), Some(mode))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (None, None),
        Err(e) => return Err(e.into()),
    };
    let bytes = data.as_deref().unwrap_or(&[]);
    // written back as it was read: Unreal Engine saves a config with non-ASCII text in UTF-16, else UTF-8
    let encoding = if bytes.starts_with(b"\xff\xfe") || bytes.starts_with(b"\xfe\xff") {
        "utf-16"
    } else if bytes.starts_with(b"\xef\xbb\xbf") {
        "utf-8-sig"
    } else {
        "utf-8"
    };
    let text = decode(bytes, encoding);
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let new = encode(
        &with_values(&text.replace("\r\n", "\n"), values).replace('\n', eol),
        encoding,
    );
    let backup = with_suffix(path, BACKUP);
    if let Some(data) = &data
        && lexists(Path::new(&backup))
        && dk::fs::sha256_file(Path::new(&backup))? != dk::fs::sha256(data)
    {
        return Err(error(format!(
            "{ENGINE_INI}{BACKUP} in the game's settings is not its {ENGINE_INI}; leaving both alone"
        )));
    }
    shared.entry.insert(
        "engine_ini".into(),
        json!({"path": path, "existed": data.is_some(), "mode": mode, "sha256": dk::fs::sha256(&new)}),
    );
    shared.save()?;
    if data.is_some() {
        copy2(Path::new(path), Path::new(&backup))?;
    }
    let options = WriteOptions {
        mode: Some(0o444),
        ..Default::default()
    };
    dk::fs::write_atomic(Path::new(path), Content::Bytes(&new), &options)?;
    Ok(())
}

/// Put the game's Engine.ini back as it was, while it is still what we wrote.
fn undo_engine_ini(entry: &mut Map<String, Value>, kept: &mut Vec<String>) -> Result<(), Error> {
    let Some(ini) = entry
        .get("engine_ini")
        .filter(|i| values::truthy(i))
        .cloned()
    else {
        return Ok(());
    };
    let path = ini["path"].as_str().unwrap_or("").to_owned();
    let backup = with_suffix(&path, BACKUP);
    let current = match Path::new(&path).is_file() {
        true => Some(dk::fs::sha256_file(Path::new(&path))?),
        false => None,
    };
    let field = |k: &str| ini.get(k).cloned().ok_or_else(|| key_error(k));
    let ours = ini["sha256"].as_str().map(str::to_owned);
    // what a kill left beside it
    let _ = std::fs::remove_file(with_suffix(&backup, OLD_TMP));
    let _ = dk::fs::sweep_temp(Path::new(&dirname(&path)));
    let original = dk::fs::sha256_file(Path::new(&backup)).ok();
    let untouched = match &original {
        Some(original) => current.as_ref() == Some(original),
        None => values::truthy(&field("existed")?),
    };
    if current.is_some() && current != ours && untouched {
        // the write failed or was cut off before it
        if original.is_some() {
            std::fs::remove_file(&backup)?;
        }
    } else if current.is_some() && current != ours {
        kept.push(ENGINE_INI.into()); // changed since: the user's now (the original stays beside it)
    } else if values::truthy(&field("existed")?) && Path::new(&backup).is_file() {
        if current.is_some() {
            chmod(Path::new(&path), 0o644)?; // ours is read-only, which Windows will not replace
        }
        std::fs::rename(&backup, &path)?;
        let mode = field("mode")?.as_u64().map_or(0o644, |m| m as u32);
        chmod(Path::new(&path), mode)?;
    } else if current.is_some() && !values::truthy(&field("existed")?) {
        chmod(Path::new(&path), 0o644)?;
        std::fs::remove_file(&path)?;
    }
    entry.shift_remove("engine_ini");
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

/// Bring every game's files up to a new build. `sources_for(entry)` gives {name: file}. Only files that are still ours are replaced, so nothing the user
/// put there is touched; a running game keeps the DLL it loaded.
pub fn refresh(
    manifest: &mut Manifest,
    sources_for: impl Fn(&Map<String, Value>) -> Result<Vec<(String, String)>, Error>,
) -> Refreshed {
    let mut done = Refreshed::default();
    let keys: Vec<String> = manifest.entries.keys().cloned().collect();
    for key in keys {
        let entry = manifest.entry(&key).cloned().unwrap_or_default();
        let result = sources_for(&entry).and_then(|s| refresh_game(manifest, &key, &s));
        match result {
            Ok((changed, left)) => {
                done.updated += usize::from(changed);
                if left {
                    warn!("refresh {key}: its ReShade DLL is not ours, left alone");
                    done.left
                        .push(entry.get("name").map_or(key, values::str_of));
                }
            }
            Err(e) => {
                error!("refresh {key}: {e}");
                let name = entry.get("name").map_or(key, values::str_of);
                done.failed.push(format!("{name} ({})", e.shown()));
            }
        }
    }
    done
}

/// Whether the game got new files, and whether its ReShade DLL was left alone as not ours.
fn refresh_game(
    manifest: &mut Manifest,
    key: &str,
    sources: &[(String, String)],
) -> Result<(bool, bool), Error> {
    let mut entry = manifest.entry(key).cloned().unwrap_or_default();
    let target = entry["target_dir"].as_str().unwrap_or("").to_owned();
    let dll = format!("{}.dll", text_field(&entry, "api")?);
    let bits = entry.get("bits").cloned().unwrap_or_default();
    let there = of_bits(of_folder(manifest, &target), &bits); // the folder's other entry may have put a newer one there
    let build = sources.iter().find(|(name, _)| *name == dll);
    let left = dk::fs::sha256_file(Path::new(&join(&target, &dll))).is_ok_and(|found| {
        !put_there(&there, &dll, &found)
            && build.is_some_and(|(_, src)| {
                dk::fs::sha256_file(Path::new(src)).is_ok_and(|wanted| wanted != found)
            })
    });
    let mut new = vec![];
    for (name, src) in sources {
        let recorded = entry.get("files").and_then(|f| f.get(name)).cloned();
        let Some(recorded) = recorded.filter(values::truthy) else {
            continue;
        };
        let data = std::fs::read(src)?;
        let digest = dk::fs::sha256(&data);
        if recorded == json!(digest) && entry.get("replacing").is_none() {
            continue;
        }
        if !Path::new(&target).is_dir() {
            return Err(error("its folder is not available"));
        }
        let path = join(&target, name);
        let found = dk::fs::sha256_file(Path::new(&path)).ok();
        if found.is_some_and(|f| f == digest || put_there(&there, name, &f)) {
            new.push((name.clone(), digest, data));
        }
    }
    if new.is_empty() {
        return Ok((false, left));
    }
    record(
        &mut entry,
        new.iter().map(|(n, d, _)| (n.as_str(), d.as_str())),
    );
    let before = manifest
        .entries
        .insert(key.into(), Value::Object(entry.clone()));
    if let Err(e) = manifest.save() {
        manifest
            .entries
            .insert(key.into(), before.expect("was there"));
        return Err(e);
    }
    for (name, _, data) in &new {
        place(&join(&target, name), data)?;
    }
    entry.shift_remove("replacing");
    manifest.entries.insert(key.into(), Value::Object(entry));
    manifest.save()?;
    Ok((true, left))
}

/// What an earlier run left unfinished: temp files in the folders of games set up, and games whose turn-on or turn-off
/// was cut off, which are turned off. Returns the names of those games. Call it before anything else is written there.
pub fn finish(manifest: &mut Manifest) -> Vec<String> {
    let mut names = vec![];
    if !manifest.problem.is_empty() {
        return names;
    }
    let keys: Vec<String> = manifest.entries.keys().cloned().collect();
    for key in keys {
        let entry = manifest.entry(&key).cloned().unwrap_or_default();
        let target = entry
            .get("target_dir")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !Path::new(target).is_dir() {
            continue; // an SD card that is out: at a start with it in
        }
        let files = entry.get("files").and_then(Value::as_object);
        let files = files.into_iter().flatten().map(|(n, _)| n.as_str());
        for name in files.chain([INI, PRESET]) {
            let _ = std::fs::remove_file(join(target, &with_suffix(name, OLD_TMP)));
        }
        if let Err(e) = dk::fs::sweep_temp(Path::new(target)) {
            warn!("leftover temp files in {target}: {e}");
        }
        if !entry.get("enabled_at").is_some_and(values::truthy) {
            let appid = serde_json::from_str(&key).unwrap_or(json!(key)); // a number, as the panel gives it
            match disable(manifest, &appid) {
                Ok(_) => names.push(entry.get("name").map_or(key, values::str_of)),
                Err(e) => warn!("{key} is still half turned on: {e}"),
            }
        }
    }
    names
}

/// Remove what we installed. Returns the files left because they changed.
pub fn disable(manifest: &mut Manifest, appid: &Value) -> Result<Vec<String>, Error> {
    turn_off(manifest, appid, None)
}

/// `again`: what the game is set up with right after this, and the folder. In the same folder the files set aside stay
/// so, in an entry that is not on yet: `enable` goes on from it, or puts them back when it fails.
fn turn_off(
    manifest: &mut Manifest,
    appid: &Value,
    again: Option<(&Setup, &str)>,
) -> Result<Vec<String>, Error> {
    let Some(key) = manifest.key(appid)? else {
        return Ok(vec![]);
    };
    let mut entry = manifest.entry(&key).cloned().unwrap_or_default();
    let target_dir = text_field(&entry, "target_dir")?.to_owned();
    if !Path::new(&target_dir).is_dir() {
        if !gone(&entry) {
            // an SD card taken out: forgetting the game would orphan its files
            return Err(error(
                "the game's folder is not available (is its SD card in?); nothing was changed",
            ));
        }
        forget(manifest, &key)?; // uninstalled or deleted: nothing of ours is left there
        return Ok(vec![]);
    }
    if let Some(wine) = entry.get("wine").filter(|w| values::truthy(w)).cloned() {
        // first: refused or failed, nothing else is changed either
        let field = |k: &str| wine.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        if prefix_in_use(&field("prefix")) {
            return Err(error(CLOSE_FIRST));
        }
        remove_dll_override(&field("prefix"), &field("exe"), &field("dll"))
            .map_err(|e| wrap("could not change the game's Wine settings", e))?;
        entry.shift_remove("wine");
        manifest
            .entries
            .insert(key.clone(), Value::Object(entry.clone()));
        manifest.save()?;
    }
    // off from here on: cut off before the end, the next start goes on (finish)
    entry.shift_remove("enabled_at");
    manifest
        .entries
        .insert(key.clone(), Value::Object(entry.clone()));
    let _ = manifest.save(); // a full disk does not keep a game on; the save at the end tells
    let mut kept: Vec<String> = entry
        .get("theirs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|n| Path::new(&target_dir).join(n).exists())
        .filter(|n| !another_put(manifest, &key, &target_dir, n))
        .map(str::to_owned)
        .collect();
    let mut backups = entry
        .get("backups")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut files = entry
        .get("files")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let again = again.filter(|(_, target)| *target == target_dir && !backups.is_empty());
    let held = again.map(|_| std::mem::take(&mut backups));
    hand_over(manifest, &key, &target_dir, &mut files, &mut backups);
    for name in files.keys() {
        let path = Path::new(&target_dir).join(name);
        let result = (|| -> Result<(), Error> {
            if !path.exists() {
                return Ok(());
            }
            let current = dk::fs::sha256_file(&path)?;
            if ours(&entry, name, &current) {
                std::fs::remove_file(&path)?;
            } else if entry.get("backups").and_then(|b| b.get(name)) != Some(&json!(current)) {
                kept.push(name.clone()); // else the game's own is back: handled below
            }
            Ok(())
        })();
        if result.is_err() {
            kept.push(name.clone());
        }
    }
    for (name, digest) in &backups {
        let path = Path::new(&target_dir).join(name);
        let backup = PathBuf::from(with_suffix(&s(&path), BACKUP));
        let result = (|| -> Result<(), Error> {
            if !lexists(&backup) {
                return Ok(());
            }
            if !lexists(&path) {
                std::fs::rename(&backup, &path)?;
            } else if Some(dk::fs::sha256_file(&path)?.as_str()) == digest.as_str() {
                std::fs::remove_file(&backup)?; // the game put its own back (an update, Steam's file check)
            } else {
                kept.push(format!("{name}{BACKUP}"));
            }
            Ok(())
        })();
        if result.is_err() {
            kept.push(format!("{name}{BACKUP}"));
        }
    }
    match undo_engine_ini(&mut entry, &mut kept) {
        Ok(()) => {}
        Err(e) if e.is_os() => kept.push(ENGINE_INI.into()),
        Err(e) => return Err(e),
    }
    if let (Some((setup, _)), Some(held)) = (again, held) {
        let entry = json!({"name": setup.game.name, "target_dir": target_dir, "files": {}, "exe": setup.exe,
                           "api": setup.api, "bits": setup.bits, "backups": held});
        // saved by `enable` before it writes a file; until then the list on disk still says how to undo the old set-up
        manifest.entries.insert(key, entry);
        return Ok(kept);
    }
    // ReShade.log stays with ReShade.ini: it is what tells why ReShade did not work, often the reason to turn it off
    manifest.entries.shift_remove(&key);
    manifest.save()?;
    Ok(kept)
}

/// Whether a file that was there before this game was turned on is another entry's, so ours and not the user's.
fn another_put(manifest: &Manifest, key: &str, target_dir: &str, name: &str) -> bool {
    manifest.entries.iter().any(|(k, other)| {
        k != key
            && other.get("target_dir").and_then(Value::as_str) == Some(target_dir)
            && other.get("files").and_then(|f| f.get(name)).is_some()
    })
}

/// Files another entry for the same folder also uses (a Steam game and a shortcut to its executable) stay, and become
/// that entry's: the last one turned off removes them and puts back what was set aside.
fn hand_over(
    manifest: &mut Manifest,
    key: &str,
    target_dir: &str,
    files: &mut Map<String, Value>,
    backups: &mut Map<String, Value>,
) {
    for (_, other) in manifest.entries.iter_mut().filter(|(k, _)| *k != key) {
        let Some(other) = other.as_object_mut() else {
            continue;
        };
        if other.get("target_dir").and_then(Value::as_str) != Some(target_dir) {
            continue;
        }
        let hdr = other.get("autohdr").is_some_and(values::truthy);
        files.retain(|name, digest| {
            let found = other.get("theirs").and_then(Value::as_array);
            let found = found.is_some_and(|t| t.contains(&json!(name)));
            let own = other.get("files").and_then(|f| f.get(name)).is_some();
            if !(found || own || (hdr && name == PRESET)) {
                return true;
            }
            if let Some(Value::Array(theirs)) = other.get_mut("theirs") {
                theirs.retain(|t| t != name);
            }
            let path = Path::new(target_dir).join(name);
            if backups.contains_key(name) && !lexists(&path) {
                return true; // a replacement that failed: the file set aside goes back, and the other's page tells
            }
            // of two records the one of the file that is there now
            let current = dk::fs::sha256_file(&path).is_ok_and(|d| *digest == json!(d));
            for (part, value, newer) in [
                ("files", Some(&*digest), current),
                ("backups", backups.get(name), false),
            ] {
                let Some(value) = value.cloned() else {
                    continue;
                };
                let part = other.entry(part).or_insert_with(|| json!({}));
                if let Value::Object(part) = part
                    && (newer || !part.contains_key(name))
                {
                    part.insert(name.clone(), value);
                }
            }
            backups.shift_remove(name);
            false
        });
        // the rest: another ReShade stays aside while the other's DLL is there, whatever its API; the compiler while the
        // other uses ours
        let api = other.get("api").and_then(Value::as_str).unwrap_or("");
        let dll = format!("{api}.dll");
        let compiler = other.get("files").and_then(|f| f.get(COMPILER)).is_some();
        backups.retain(|name, digest| {
            let used = match name.as_str() {
                COMPILER if !compiler => return true,
                COMPILER => COMPILER,
                _ => &dll,
            };
            if !lexists(&Path::new(target_dir).join(used)) {
                return true;
            }
            let part = other.entry("backups").or_insert_with(|| json!({}));
            if let Value::Object(part) = part {
                part.entry(name.clone()).or_insert_with(|| digest.clone());
            }
            false
        });
    }
}

/// The game's folder: target_dir without the executable's subfolders.
fn install_dir_of(entry: &Map<String, Value>) -> String {
    let mut path = entry["target_dir"].as_str().unwrap_or("").to_owned();
    let exe = entry["exe"].as_str().unwrap_or("").replace('\\', "/");
    let parts: Vec<&str> = exe.split('/').collect();
    for part in &parts[..parts.len() - 1] {
        if !part.is_empty() {
            path = dirname(&path);
        }
    }
    path
}

/// Whether the game's folder is gone for good (uninstalled, moved, deleted) rather than out of reach: the folder that
/// held it is still there, which a library on an SD card taken out is not.
fn gone(entry: &Map<String, Value>) -> bool {
    let install_dir = install_dir_of(entry);
    !Path::new(&install_dir).is_dir() && Path::new(&dirname(&install_dir)).is_dir()
}

/// Drop a game whose folder is gone. Its Wine setting goes too when its prefix is still there and free.
fn forget(manifest: &mut Manifest, key: &str) -> Result<(), Error> {
    let wine = manifest.entry(key).and_then(|e| e.get("wine")).cloned();
    if let Some(wine) = wine.filter(values::truthy) {
        let field = |k: &str| wine.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        if !prefix_in_use(&field("prefix")) {
            let _ = remove_dll_override(&field("prefix"), &field("exe"), &field("dll"));
        }
    }
    manifest.entries.shift_remove(key);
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
    let keys: Vec<String> = manifest.entries.keys().cloned().collect();
    for key in keys {
        let Some(mut entry) = manifest.entry(&key).cloned() else {
            continue;
        };
        if Path::new(entry["target_dir"].as_str().unwrap_or("")).is_dir() {
            continue;
        }
        let game = games.iter().find(|g| g.appid.to_string() == key);
        let exe = entry["exe"].as_str().unwrap_or("").to_owned();
        let name = values::str_of(&entry["name"]);
        if let Some(game) = game
            && Path::new(&join(&game.install_dir, &exe)).is_file()
        {
            let target = dirname(&join(&game.install_dir, &exe));
            entry.insert("target_dir".into(), json!(target));
            let wine_prefix_now = entry
                .get("wine")
                .filter(|w| values::truthy(w))
                .and_then(|w| w.get("prefix"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            if let Some(old) = wine_prefix_now
                && !Path::new(&old).is_dir()
            {
                // the prefix moved too, with our setting in it
                let prefix = wine_prefix(game, steam_root);
                if prefix.is_empty() {
                    entry.shift_remove("wine");
                } else if let Some(Value::Object(wine)) = entry.get_mut("wine") {
                    wine.insert("prefix".into(), json!(prefix));
                }
            }
            let marker = format!("compatdata/{key}/");
            let ini_path = entry
                .get("engine_ini")
                .filter(|i| values::truthy(i))
                .and_then(|i| i.get("path"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            if let Some(path) = ini_path
                && !Path::new(&path).is_file()
                && path.contains(&marker)
            {
                // in the prefix that moved
                let prefix = wine_prefix(game, steam_root);
                if !prefix.is_empty() {
                    let rest = path.split_once(&marker).map_or("", |(_, r)| r);
                    if let Some(Value::Object(ini)) = entry.get_mut("engine_ini") {
                        ini.insert("path".into(), json!(join(&prefix, rest)));
                    }
                }
            }
            manifest.entries.insert(key.clone(), Value::Object(entry));
            manifest.save()?;
            changed.push(format!("{name} moved to {target}"));
        } else if game.is_none() && gone(&entry) {
            forget(manifest, &key)?;
            changed.push(format!("{name} is no longer installed"));
        }
    }
    Ok(changed)
}

/// `os.path.getmtime`: seconds and nanoseconds as Python adds them.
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
pub fn loaded_since(entry: &Map<String, Value>, since: f64) -> bool {
    let folder = entry["target_dir"].as_str().unwrap_or("");
    mtime(&Path::new(folder).join(LOG)).is_some_and(|m| m >= since - 2.0)
}

#[cfg(test)]
mod tests;
