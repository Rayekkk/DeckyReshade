// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! Installed Steam games, their Windows executables, and what each one needs from ReShade (reshade_games.py).
//!
//! ReShade goes next to the executable that actually renders (Windows looks for a DLL in the program's own folder
//! first), as a 32- or 64-bit DLL to match it, named after the graphics API the game loads. All three are read from
//! the executable itself: the bitness from its PE header, the API from its import table, else from the DLL names it
//! mentions (games that load Direct3D at run time). The user can override both choices in the panel. Folders are
//! listed in the order the file system gives them, like Python's `os.walk`, so ties between executables fall the same.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::py;

/// Proxy DLL names ReShade can run as (it exports their entry points), in the order the panel lists them. dinput8
/// is a loader of last resort: ReShade then hooks whichever graphics API the game uses.
pub const APIS: [&str; 7] = [
    "dxgi", "d3d9", "d3d10", "d3d11", "d3d12", "opengl32", "dinput8",
];
/// The APIs that present through DXGI, the only ones the AutoHDR add-on can switch to HDR.
pub const DXGI_APIS: [&str; 4] = ["dxgi", "d3d10", "d3d11", "d3d12"];
/// Lower-case name fragments of anti-cheat files and folders: EAC, BattlEye, XIGNCODE, nProtect GameGuard,
/// PunkBuster, EQU8. Not "vanguard": Riot's lives outside game folders, and the word names game files (Mass
/// Effect's Vanguard class).
const ANTICHEAT: [&str; 11] = [
    "easyanticheat",
    "battleye",
    "beservice",
    "start_protected_game.exe",
    "eac_launcher",
    "xigncode",
    "gameguard",
    "npgamemon",
    "punkbuster",
    "pbsvc",
    "equ8",
];
const SKIP_DIRS: [&str; 13] = [
    "_commonredist",
    "__installer",
    "redist",
    "redistributables",
    "directx",
    "dotnetfx",
    "vcredist",
    "support",
    "thirdparty",
    "easyanticheat",
    "battleye",
    "prereqs",
    "__macosx",
];
const MAX_DEPTH: usize = 6;
const MAX_CANDIDATES: usize = 12;
const SCAN_LIMIT: u64 = 256 << 20;
const CHUNK: u64 = 1 << 22;
const MAX_FOLDER_DLLS: usize = 64;

static KV: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""([^"]+)"\s+"([^"]*)""#).unwrap());
/// Executables that are rarely the game: installers, redistributables, crash reporters, anti-cheat bootstrappers.
static NOT_GAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        concat!(
            r"(?i)unins|setup|install|redist|vcredist|dxsetup|directx|dotnet|crash|report|helper|easyanticheat|",
            r"battleye|start_protected|eac_launcher|cefprocess|webhelper|ue4prereq|touchup|cleanup|activation|",
            r"benchmark|server"
        ),
    )
    .unwrap()
});
/// Steam's own tools show up as installed apps too.
static TOOLS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(Proton|Steam Linux Runtime|Steamworks Common Redistributables|SteamVR)")
        .unwrap()
});
static VULKAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(vk|vulkan)[^/]*/|vulkan").unwrap());
static NOT_ALNUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]").unwrap());

/// One game of the library: a Steam app, or a shortcut to a Windows .exe (`exe`, `nonsteam`).
#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub appid: u64,
    pub name: String,
    pub install_dir: String,
    pub exe: Option<String>,
    pub nonsteam: bool,
}

/// A Windows executable's bitness and the DLLs it imports (lower case).
#[derive(Clone, Debug, PartialEq)]
pub struct PeInfo {
    pub bits: u32,
    pub imports: BTreeSet<String>,
}

fn text(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|d| py::lines(&d).join("\n"))
}

fn values(text: &str, key: &str) -> Vec<String> {
    KV.captures_iter(text)
        .filter(|c| c[1].to_lowercase() == key)
        .map(|c| c[2].to_owned())
        .collect()
}

/// `os.path.abspath` for realpath, which wants an absolute path.
fn abs(path: &str) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path))
}

fn s(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Steam library roots, the main one first.
pub fn libraries(steam_root: &Path) -> Vec<String> {
    let mut roots = vec![s(steam_root)];
    let Some(text) = text(&steam_root.join("steamapps").join("libraryfolders.vdf")) else {
        return roots;
    };
    for path in values(&text, "path") {
        let path = path.replace("\\\\", "\\");
        let real = dk::fs::realpath(&abs(&path));
        if !roots.iter().any(|r| dk::fs::realpath(&abs(r)) == real) {
            roots.push(path);
        }
    }
    roots
}

/// A folder's entry names in the order the file system lists them (`os.listdir`); `None` when it cannot be read.
fn listdir(dir: &Path) -> Option<Vec<OsString>> {
    Some(
        std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| e.file_name())
            .collect(),
    )
}

/// Insert or replace by app id, keeping the first one's place (a Python dict).
fn put(games: &mut Vec<Game>, game: Game) {
    match games.iter_mut().find(|g| g.appid == game.appid) {
        Some(slot) => *slot = game,
        None => games.push(game),
    }
}

fn by_name(games: &mut [Game]) {
    games.sort_by_cached_key(|g| g.name.to_lowercase());
}

/// Installed Steam apps that are not Steam tools, sorted by name. Cheap on purpose (manifests only); executables are
/// looked at when a game is picked.
pub fn scan(steam_root: &Path) -> Vec<Game> {
    let mut games = vec![];
    for lib in libraries(steam_root) {
        let apps = Path::new(&lib).join("steamapps");
        let Some(names) = listdir(&apps) else {
            continue;
        };
        for name in names {
            let Some(name) = name.to_str() else { continue };
            if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
                continue;
            }
            let Some(text) = text(&apps.join(name)) else {
                continue;
            };
            let (appid, title, installdir) = (
                values(&text, "appid"),
                values(&text, "name"),
                values(&text, "installdir"),
            );
            let (Some(appid), Some(installdir)) = (appid.first(), installdir.first()) else {
                continue;
            };
            // shortcut: ASCII digits only, Python's isdigit()/int() also take other scripts' digits
            let Some(appid) = appid
                .bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| appid.parse::<u64>().ok())
                .flatten()
            else {
                continue;
            };
            // installdir is a folder name in steamapps/common; anything path-like could lead out of the library
            if matches!(installdir.as_str(), "" | "." | "..")
                || installdir.contains('/')
                || installdir.contains('\\')
            {
                continue;
            }
            let title = title.first().unwrap_or(installdir).clone();
            let install_dir = apps.join("common").join(installdir);
            if TOOLS.is_match(&title) || !install_dir.is_dir() {
                continue;
            }
            put(
                &mut games,
                Game {
                    appid,
                    name: title,
                    install_dir: s(&install_dir),
                    exe: None,
                    nonsteam: false,
                },
            );
        }
    }
    by_name(&mut games);
    games
}

/// One map of Steam's binary KeyValues (shortcuts.vdf) from `i`: 0x00 nested map, 0x01 string, 0x02 int32, 0x08
/// end; other numbers are skipped; keys in lower case. The data may end without its last 0x08. `None` where Python
/// raised (ValueError, struct.error).
fn binary_map(data: &[u8], mut i: usize, depth: usize) -> Option<(Map<String, Value>, usize)> {
    if depth > 900 {
        return None; // shortcut: Python's RecursionError escaped the scan; a file nested this deep is not Steam's
    }
    let mut node = Map::new();
    while i < data.len() {
        let kind = data[i];
        i += 1;
        if kind == 0x08 {
            return Some((node, i));
        }
        let end = i + data.get(i..)?.iter().position(|b| *b == 0)?;
        let key = String::from_utf8_lossy(&data[i..end]).to_lowercase();
        i = end + 1;
        let value = match kind {
            0x00 => {
                let (map, next) = binary_map(data, i, depth + 1)?;
                i = next;
                Value::Object(map)
            }
            0x01 => {
                let end = i + data.get(i..)?.iter().position(|b| *b == 0)?;
                let text = String::from_utf8_lossy(&data[i..end]).into_owned();
                i = end + 1;
                Value::String(text)
            }
            0x02 => {
                let raw: [u8; 4] = data.get(i..i + 4)?.try_into().ok()?;
                i += 4;
                json!(i32::from_le_bytes(raw))
            }
            0x03 | 0x04 | 0x06 => {
                i += 4;
                continue;
            }
            0x07 | 0x0A => {
                i += 8;
                continue;
            }
            _ => return None,
        };
        node.insert(key, value);
    }
    Some((node, i))
}

/// `os.path.basename` / `os.path.dirname` of a text path.
fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn dirname(path: &str) -> String {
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

/// Non-Steam games (Steam shortcuts) that start a Windows .exe through Proton.
pub fn shortcuts(steam_root: &Path) -> Vec<Game> {
    let mut games = vec![];
    let Some(users) = listdir(&steam_root.join("userdata")) else {
        return games;
    };
    for user in users {
        let path = steam_root
            .join("userdata")
            .join(user)
            .join("config")
            .join("shortcuts.vdf");
        let Ok(data) = std::fs::read(path) else {
            continue;
        };
        let Some((root, _)) = binary_map(&data, 0, 0) else {
            continue;
        };
        let Some(Value::Object(entries)) = root.get("shortcuts") else {
            continue;
        };
        for entry in entries.values() {
            // shortcut: a value that is not a map raised AttributeError in Python; Steam never writes one
            let Value::Object(entry) = entry else {
                continue;
            };
            let exe = entry.get("exe").map(py::str_of).unwrap_or_default();
            let exe = py::strip(&exe).trim_matches('"').to_owned();
            let Some(Value::Number(appid)) = entry.get("appid") else {
                continue;
            };
            // native Linux shortcuts (and Heroic/Lutris launchers) have no Windows exe to put ReShade by
            if !exe.to_lowercase().ends_with(".exe") || !Path::new(&exe).is_file() {
                continue;
            }
            let appid = (appid.as_i64().unwrap_or(0) as u64) & 0xFFFF_FFFF;
            let name = match entry.get("appname").filter(|v| py::truthy(v)) {
                Some(name) => py::str_of(name),
                None => basename(&exe).to_owned(),
            };
            put(
                &mut games,
                Game {
                    appid,
                    name,
                    install_dir: dirname(&exe),
                    exe: Some(basename(&exe).to_owned()),
                    nonsteam: true,
                },
            );
        }
    }
    games
}

/// Steam games and non-Steam shortcuts, sorted by name.
pub fn all_games(steam_root: &Path) -> Vec<Game> {
    let mut games = scan(steam_root);
    games.extend(shortcuts(steam_root));
    by_name(&mut games);
    games
}

/// Up to `n` bytes from the file's position (Python's `f.read(n)`).
fn read_n(file: &mut std::fs::File, n: u64) -> std::io::Result<Vec<u8>> {
    let mut out = vec![];
    file.take(n).read_to_end(&mut out)?;
    Ok(out)
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// The bitness of a PE machine field.
pub fn machine_bits(machine: u16) -> Option<u32> {
    match machine {
        0x14C => Some(32),
        0x8664 => Some(64),
        _ => None,
    }
}

/// (va, vsize, raw_size, raw_ptr) of each section.
fn rva_to_offset(sections: &[(u64, u64, u64, u64)], rva: u64) -> Option<u64> {
    sections
        .iter()
        .find(|(va, vsize, raw_size, _)| *va <= rva && rva < va + (*vsize).max(*raw_size))
        .map(|(va, _, _, raw_ptr)| raw_ptr + rva - va)
}

/// The bitness and imported DLL names of a Windows executable or DLL, `None` for anything else.
pub fn pe_info(path: &Path) -> Option<PeInfo> {
    let mut f = std::fs::File::open(path).ok()?;
    let head = read_n(&mut f, 4096).ok()?;
    if head.get(..2) != Some(b"MZ") || head.len() < 64 {
        return None;
    }
    let pe = u32_at(&head, 0x3C)?;
    f.seek(SeekFrom::Start(u64::from(pe))).ok()?;
    let coff = read_n(&mut f, 24).ok()?;
    if coff.len() < 24 || &coff[..4] != b"PE\0\0" {
        return None;
    }
    let (machine, n_sections, opt_size) =
        (u16_at(&coff, 4)?, u16_at(&coff, 6)?, u16_at(&coff, 20)?);
    let bits = machine_bits(machine)?;
    let opt = read_n(&mut f, u64::from(opt_size)).ok()?;
    let mut imports = BTreeSet::new();
    // data directory 1 (imports) sits after the standard and Windows-specific fields: 96 bytes in PE32, 112 in PE32+
    let dirs = if bits == 32 { 96 } else { 112 };
    if opt.len() >= dirs + 16 {
        let rva = u64::from(u32_at(&opt, dirs + 8)?);
        let table = read_n(&mut f, 40 * u64::from(n_sections.min(96))).ok()?;
        let sections: Vec<(u64, u64, u64, u64)> = (0..table.len() / 40)
            .map(|i| {
                let at = |k: usize| u64::from(u32_at(&table, i * 40 + 8 + 4 * k).unwrap_or(0));
                (at(1), at(0), at(2), at(3))
            })
            .collect();
        let offset = match rva {
            0 => None,
            rva => rva_to_offset(&sections, rva),
        };
        if let Some(offset) = offset {
            for i in 0..512u64 {
                f.seek(SeekFrom::Start(offset + i * 20)).ok()?;
                let descriptor = read_n(&mut f, 20).ok()?;
                if descriptor.len() < 20 || descriptor.iter().all(|b| *b == 0) {
                    break;
                }
                let name_rva = u64::from(u32_at(&descriptor, 12)?);
                if let Some(name_at) = rva_to_offset(&sections, name_rva) {
                    f.seek(SeekFrom::Start(name_at)).ok()?;
                    let raw = read_n(&mut f, 256).ok()?;
                    let name = raw.split(|b| *b == 0).next().unwrap_or(&[]);
                    let name: String = name
                        .iter()
                        .map(|b| match b.is_ascii() {
                            true => char::from(*b),
                            false => '\u{fffd}',
                        })
                        .collect();
                    imports.insert(name.to_lowercase());
                }
            }
        }
    }
    Some(PeInfo { bits, imports })
}

/// Which of `names` occur (case-insensitively) in the first SCAN_LIMIT bytes of `path`, read in Python's 4 MiB
/// chunks; reading stops early once any of `enough` is found. An unreadable file names what was read so far.
fn mentions(path: &Path, names: &[&str], enough: &[&str]) -> BTreeSet<String> {
    let mut found: BTreeSet<String> = BTreeSet::new();
    let Ok(mut f) = std::fs::File::open(path) else {
        return found;
    };
    let (mut tail, mut read) = (Vec::<u8>::new(), 0u64);
    while read < SCAN_LIMIT
        && found.len() < names.len()
        && !enough.iter().any(|n| found.contains(*n))
    {
        let Ok(chunk) = read_n(&mut f, CHUNK) else {
            break;
        };
        if chunk.is_empty() {
            break;
        }
        read += chunk.len() as u64;
        let mut window = std::mem::take(&mut tail);
        window.extend(chunk.iter().map(u8::to_ascii_lowercase));
        for name in names {
            if window.windows(name.len()).any(|w| w == name.as_bytes()) {
                found.insert((*name).to_owned());
            }
        }
        tail = window[window.len().saturating_sub(32)..].to_vec();
    }
    found
}

fn api_from(names: &BTreeSet<String>) -> Option<&'static str> {
    let has = |list: &[&str]| list.iter().any(|n| names.contains(*n));
    if has(&[
        "d3d12.dll",
        "d3d11.dll",
        "d3d10.dll",
        "d3d10_1.dll",
        "dxgi.dll",
    ]) {
        Some("dxgi")
    } else if has(&["d3d9.dll", "d3d8.dll"]) {
        Some("d3d9") // Proton's DXVK runs Direct3D 8 on top of its d3d9, where ReShade hooks in
    } else if has(&["opengl32.dll"]) {
        Some("opengl32")
    } else if has(&["vulkan-1.dll"]) {
        Some("vulkan")
    } else {
        None
    }
}

/// (api, how): api is one of APIS or "vulkan" (which a DLL cannot hook); how is imports, strings or default.
///
/// Unity games render from UnityPlayer.dll next to a small launcher exe, so that file is read along with the exe.
/// Only a DirectX 10-12 import decides on its own; else the DLL names the files mention count too, newer DirectX
/// first. When the exe says nothing (the engine is a DLL beside it, as in Hades), the imports of the DLLs in its
/// folder are read.
pub fn detect_api(exe_path: &Path) -> (&'static str, &'static str) {
    let folder = exe_path.parent().unwrap_or(Path::new(""));
    let mut files = vec![exe_path.to_owned()];
    let unity = folder.join("UnityPlayer.dll");
    if unity.is_file() {
        files.push(unity);
    }
    let mut imported = BTreeSet::new();
    for path in &files {
        imported.extend(pe_info(path).map(|i| i.imports).unwrap_or_default());
    }
    let api = api_from(&imported);
    if api == Some("dxgi") {
        return ("dxgi", "imports");
    }
    let wanted = [
        "d3d12.dll",
        "d3d11.dll",
        "d3d10.dll",
        "dxgi.dll",
        "d3d9.dll",
        "d3d8.dll",
        "opengl32.dll",
        "vulkan-1.dll",
    ];
    let mut mentioned = BTreeSet::new();
    for path in &files {
        mentioned.extend(mentions(path, &wanted, &wanted[..4]));
        if api_from(&mentioned) == Some("dxgi") {
            break;
        }
    }
    let both: BTreeSet<String> = imported.union(&mentioned).cloned().collect();
    if let Some(found) = api_from(&both) {
        return (
            found,
            if Some(found) == api {
                "imports"
            } else {
                "strings"
            },
        );
    }
    match api_from(&folder_imports(folder)) {
        Some(found) => (found, "imports"),
        None => ("dxgi", "default"),
    }
}

/// The imports of the DLLs beside an exe, but not ours (never evidence of the game's API).
fn folder_imports(folder: &Path) -> BTreeSet<String> {
    let ours = |n: &str| {
        n == "d3dcompiler_47.dll" || APIS.iter().any(|a| n.strip_suffix(".dll") == Some(a))
    };
    let Some(names) = listdir(folder) else {
        return BTreeSet::new();
    };
    let mut names: Vec<String> = names
        .into_iter()
        .filter_map(|n| n.into_string().ok())
        .filter(|n| {
            let lower = n.to_lowercase();
            lower.ends_with(".dll") && !ours(&lower)
        })
        .collect();
    names.sort();
    let mut imported = BTreeSet::new();
    for name in names.iter().take(MAX_FOLDER_DLLS) {
        imported.extend(
            pe_info(&folder.join(name))
                .map(|i| i.imports)
                .unwrap_or_default(),
        );
    }
    imported
}

/// Lower-case paths, with forward slashes, of the .exe files running processes were started with (under Proton a
/// Windows path such as S:\steamapps\common\Hades\x64\Hades.exe).
fn running_exes() -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let Some(pids) = listdir(Path::new("/proc")) else {
        return found;
    };
    for pid in pids {
        let Some(pid) = pid
            .to_str()
            .filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        let Ok(mut f) = std::fs::File::open(format!("/proc/{pid}/cmdline")) else {
            continue;
        };
        let Ok(data) = read_n(&mut f, 4096) else {
            continue;
        };
        for arg in data.split(|b| *b == 0).take(3) {
            if arg.to_ascii_lowercase().ends_with(b".exe") {
                found.insert(
                    String::from_utf8_lossy(arg)
                        .replace('\\', "/")
                        .to_lowercase(),
                );
            }
        }
    }
    found
}

fn score(rel: &str, size: u64, game_name: &str) -> f64 {
    let name = basename(rel).to_lowercase();
    let stem_part: String = name
        .chars()
        .take(name.chars().count().saturating_sub(4))
        .collect();
    let stem = NOT_ALNUM.replace_all(&stem_part, "");
    let title_lower = game_name.to_lowercase();
    let title = NOT_ALNUM.replace_all(&title_lower, "");
    let mut score = size as f64 / f64::from(1 << 20); // the renderer is usually the biggest executable
    if name.contains("shipping") {
        score += 500.0; // Unreal Engine's real game binary
    }
    if !stem.is_empty() && !title.is_empty() && (title.contains(&*stem) || stem.contains(&*title)) {
        score += 200.0;
    }
    if name.contains("launcher") {
        score -= 300.0;
    }
    if VULKAN.is_match(&rel.to_lowercase()) {
        score -= 400.0; // a game's Vulkan build (Hades' x64Vk): ReShade cannot hook it, its DirectX build is the one
    }
    if NOT_GAME.is_match(&name) {
        score -= 1000.0; // still listed: a game can be called "Crash ..." or "... Server"
    }
    score - 5.0 * rel.matches('/').count() as f64
}

/// A folder's entries as `os.walk` sorts them: (name, is a folder with links followed, is a link).
fn entries(dir: &Path) -> Option<Vec<(OsString, bool, bool)>> {
    let list = std::fs::read_dir(dir).ok()?;
    Some(
        list.flatten()
            .map(|e| {
                let link = e.file_type().is_ok_and(|t| t.is_symlink());
                let folder = match link {
                    true => std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir()),
                    false => e.file_type().is_ok_and(|t| t.is_dir()),
                };
                (e.file_name(), folder, link)
            })
            .collect(),
    )
}

/// Executables worth offering for one game, best first, and whether it ships anti-cheat:
/// `{"candidates": [{"exe": path relative to install_dir, "bits"}], "anticheat"}`. `os.walk` from the top, linked
/// folders listed but not entered. shortcut: an executable whose path is not UTF-8 is not offered (Python listed it
/// with `\udcXX` escapes), rare in Steam folders.
pub fn inspect(game: &Game) -> (Vec<Map<String, Value>>, bool) {
    let install_dir = game.install_dir.as_str();
    let slashes = |p: &str| p.matches('/').count();
    let base_depth = slashes(install_dir.trim_end_matches('/'));
    let folder = basename(install_dir.trim_end_matches('/')).to_lowercase();
    let running = running_exes();
    let mut found: Vec<(f64, Map<String, Value>)> = vec![];
    let mut anticheat = false;
    // (folder path as text, its path relative to install_dir)
    let mut todo: Vec<(PathBuf, String)> = vec![(PathBuf::from(install_dir), String::new())];
    while let Some((root, rel_root)) = todo.pop() {
        let Some(list) = entries(&root) else {
            continue;
        };
        let lowered = |n: &OsString| n.to_string_lossy().to_lowercase();
        if list
            .iter()
            .any(|(n, _, _)| ANTICHEAT.iter().any(|m| lowered(n).contains(m)))
        {
            anticheat = true;
        }
        let depth = slashes(&root.to_string_lossy()).saturating_sub(base_depth);
        let (dirs, files): (Vec<_>, Vec<_>) = list.into_iter().partition(|(_, dir, _)| *dir);
        for (name, _, _) in &files {
            let Some(name) = name.to_str() else { continue };
            if !name.to_lowercase().ends_with(".exe") {
                continue;
            }
            let path = root.join(name);
            let Some(info) = pe_info(&path) else {
                continue;
            };
            let rel = match rel_root.is_empty() {
                true => name.to_owned(),
                false => format!("{rel_root}/{name}"),
            };
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            let mut candidate = Map::new();
            candidate.insert("exe".into(), json!(rel));
            candidate.insert("bits".into(), json!(info.bits));
            let mut points = score(&rel, meta.len(), &game.name);
            // under Proton the path is S:/steamapps/common/<folder>/<rel>: the folder keeps another game's Game.exe
            // out
            let suffix = format!("/{folder}/{}", rel.to_lowercase());
            if running.iter().any(|p| p.ends_with(&suffix)) {
                candidate.insert("running".into(), json!(true));
                points += 2e9;
            } else if game.exe.as_deref() == Some(rel.as_str()) {
                points += 1e9;
            }
            found.push((points, candidate));
        }
        if depth >= MAX_DEPTH {
            continue;
        }
        // depth first, in listing order: pushed last to first
        for (name, _, link) in dirs.iter().rev() {
            let lower = lowered(name);
            if *link || SKIP_DIRS.contains(&lower.as_str()) {
                continue;
            }
            let Some(text) = name.to_str() else {
                // walked for anti-cheat, its executables not offered
                todo.push((root.join(name), "\u{0}".into()));
                continue;
            };
            let rel = match rel_root.is_empty() {
                true => text.to_owned(),
                false => format!("{rel_root}/{text}"),
            };
            todo.push((root.join(name), rel));
        }
    }
    found.retain(|(_, c)| !c["exe"].as_str().unwrap_or("").contains('\0'));
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let candidates = found
        .into_iter()
        .take(MAX_CANDIDATES)
        .map(|(_, c)| c)
        .collect();
    (candidates, anticheat)
}

#[cfg(test)]
pub(crate) mod tests;
