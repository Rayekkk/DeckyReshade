// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! RenoDX: per-game HDR mods that run as ReShade add-ons (github.com/clshortfuse/renodx), reshade_renodx.py.
//!
//! The list of mods is the "Mods" page of the RenoDX wiki: a Markdown table of name, maintainer, download badges and a
//! status. A mod can be installed here when the table links its .addon64/.addon32 file directly, from the GitHub
//! Pages or GitHub releases of an author in AUTHORS; the others are shown with their status and a link.
//!
//! Engine-wide mods ("Multi-Game Mods": ENGINES) are offered only for the games their own tables list, as
//! `<game> (<engine>)` with the table's note, and installed from here only where that game is working and its note
//! asks for nothing the plugin cannot do (BY_HAND). An Unreal Engine Extended game whose note starts with
//! "Engine.ini" gets its HDR values (`engine_ini_all`, or only those after "Only add") and the mod's Upgrade Path set
//! to Off.
//!
//! A file is installed only from a known author's GitHub release and only when it matches the SHA-256 GitHub reports
//! for that release asset and is a Windows DLL of the expected bitness. Mods are kept as the JSON the list was saved
//! as (renodx.json), so a list saved by Python reads and writes back the same.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use dk::Error;
use dk::net::{Cancel, Options, Redirects};
use regex::Regex;
use serde_json::{Map, Value, json};
use unicode_normalization::UnicodeNormalization;

use crate::games::pe_info;
use crate::values;

const LIST_URL: &str = "https://raw.githubusercontent.com/wiki/clshortfuse/renodx/Mods.md";
const MAX_LIST: usize = 4 << 20;
/// the Unity engine-wide add-on is about 105 MB (its shaders built in)
const MAX_ADDON: i64 = 256 << 20;
/// GitHub's description of a release with 500+ assets is about 1 MB
const MAX_RELEASE: usize = 8 << 20;
/// GitHub accounts of the RenoDX authors whose add-ons can be installed from here: every account the wiki's mod list
/// linked a file from on 2026-10-27 (24 accounts, 275 files). A new author is added here and ships with a plugin
/// release.
const AUTHORS: [&str; 24] = [
    "akuru-q",
    "chrisboyer2",
    "clshortfuse",
    "commandgenius",
    "danaforever",
    "hartapfel",
    "hboyyt",
    "itsthesewerrat",
    "izueh",
    "jhi721",
    "legoliamneeson",
    "marat569",
    "mohannedelfatih",
    "mqhaji",
    "notvoosh",
    "oopydoopy",
    "pmnoxx",
    "rankftw",
    "sgtforgery",
    "skyline330",
    "souperman9",
    "steve161803",
    "theedmaster87",
    "toru77",
];
const WIKI_PAGE: &str = "https://github.com/clshortfuse/renodx/wiki/Mods";
/// the most precise first: a game in both Unreal tables gets the Extended rework
const ENGINES: [&str; 3] = ["Unreal Engine Extended", "Unreal Engine", "Unity Engine"];

static FILE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\((https://[^)\s]+?/([\w.-]+?\.addon(32|64)))\)").unwrap());
static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\((https?://[^)\s]+)\)").unwrap());
static NOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\(#\s*"([^"]*)"\)"#).unwrap());
static PAGES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\Ahttps://([A-Za-z0-9-]+)\.github\.io/([\w.-]+)/([\w.-]+\.addon(?:32|64))\z")
        .unwrap()
});
static RELEASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\Ahttps://github\.com/([A-Za-z0-9-]+)/([\w.-]+)/releases/download/([\w.-]+)/",
        r"([\w.-]+\.addon(?:32|64))\z"
    ))
    .unwrap()
});
static DIGEST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\Asha256:([0-9a-fA-F]{64})\z").unwrap());
static BY_HAND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)engine\.ini|discord|dlss|nexus|\bbuild\b").unwrap());
static ENGINE_INI_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)engine\.ini").unwrap());
static HTML: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static CVAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(r\.[\w.]+)=([\w.]+)").unwrap());
static UPGRADE_OFF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)upgrade path:\s*off").unwrap());
static STATUS_MARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\[\]*_`]").unwrap());
static TICKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[`*]").unwrap());
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static BADGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]\((https?://[^)\s]+)\)").unwrap());
static MARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new("[™®©]").unwrap());
static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([^)]*\)").unwrap());
static LIST_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n#{1,2} ").unwrap());
static TOP_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n# ").unwrap());
static ENGINE_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n ?### ").unwrap());

pub fn error(message: impl Into<String>) -> Error {
    Error::new("RenoDXError", message)
}

/// Unreal Engine Extended's Engine.ini for HDR, as its wiki section gives it (the LUT line: real-time sliders on
/// UE 5.3+).
fn engine_ini_all() -> Map<String, Value> {
    let value = json!({"SystemSettings": {"r.AllowHDR": "1", "r.HDR.EnableHDROutput": "1",
                                          "r.HDR.Display.OutputDevice": "3", "r.HDR.Display.ColorGamut": "2",
                                          "r.HDR.UI.CompositeMode": "1"},
                       "/Script/Engine.RendererSettings": {"r.LUT.UpdateEveryFrame": "1"}});
    value.as_object().cloned().expect("an object")
}

/// The Engine.ini values a game's note asks for (all of `engine_ini_all`, or only the ones after "Only add").
fn engine_ini(note: &str) -> Map<String, Value> {
    let lowered = note.to_lowercase();
    let Some(at) = lowered.find("only add") else {
        return engine_ini_all();
    };
    // the index counts the lowered text's characters, as Python's str.find does; it slices the note as it is
    let skip = lowered[..at].chars().count();
    let rest: String = note.chars().skip(skip).collect();
    let all = engine_ini_all();
    let mut values = Map::new();
    for found in CVAR.captures_iter(&rest) {
        let (name, value) = (&found[1], &found[2]);
        let section = all
            .iter()
            .find(|(_, keys)| keys.get(name).is_some())
            .map_or("SystemSettings", |(s, _)| s.as_str());
        let keys = values
            .entry(section)
            .or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(keys) = keys {
            keys.insert(name.to_owned(), json!(value));
        }
    }
    if values.is_empty() { all } else { values }
}

/// A name reduced for matching: 'God of War Ragnarök™' -> 'godofwarragnarok'.
pub fn key(name: &str) -> String {
    let name = MARKS.replace_all(name, ""); // NFKD would turn ™ into "TM"
    name.nfkd()
        .filter(char::is_ascii)
        .map(|c| c.to_ascii_lowercase())
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

/// key() without bracketed parts: 'God of War (2018)' and 'Path of Exile 2 (DX11)' match the store names.
pub fn base_key(name: &str) -> String {
    key(&BRACKETS.replace_all(name, ""))
}

/// (author, repo, release tag, file) of a mod file a known author publishes on GitHub.
pub fn source(url: &str) -> Option<(String, String, String, String)> {
    let (author, repo, tag, name) = if let Some(m) = PAGES.captures(url) {
        (
            m[1].to_owned(),
            m[2].to_owned(),
            "snapshot".to_owned(),
            m[3].to_owned(),
        )
    } else {
        let m = RELEASE.captures(url)?;
        (
            m[1].to_owned(),
            m[2].to_owned(),
            m[3].to_owned(),
            m[4].to_owned(),
        )
    };
    AUTHORS
        .contains(&author.to_lowercase().as_str())
        .then_some((author, repo, tag, name))
}

/// `source(url or "")` of a value read from a saved list: only text can be a known file.
fn source_of(url: Option<&Value>) -> Option<(String, String, String, String)> {
    url.and_then(Value::as_str).and_then(source)
}

pub fn trusted(url: &Value) -> bool {
    source_of(Some(url)).is_some()
}

/// Where a mod's file comes from, shown before it is installed: 'github.com/mqhaji', or '' for none.
pub fn host(url: Option<&Value>) -> String {
    source_of(url).map_or(String::new(), |f| format!("github.com/{}", f.0))
}

fn link_text(text: &str) -> String {
    LINK.replace_all(text, "$1").into_owned()
}

/// (status, note) of a status cell.
fn status(cell: &str) -> (&'static str, String) {
    let note = || {
        NOTE.captures(cell)
            .map_or(String::new(), |m| m[1].to_owned())
    };
    if cell.contains("white_check_mark") || cell.contains('✅') {
        return ("working", note());
    }
    if cell.contains("construction") || cell.contains('\u{1f6a7}') {
        return ("wip", note());
    }
    let plain = STATUS_MARKS.replace_all(&link_text(cell), "").into_owned();
    ("other", values::strip(&plain).to_owned())
}

/// The cells of a Markdown table's rows, without its header and alignment lines.
fn rows(section: &str) -> Vec<Vec<String>> {
    let mut out = vec![];
    for line in values::splitlines(section) {
        let cells: Vec<String> = values::strip(line)
            .trim_matches('|')
            .split('|')
            .map(|c| values::strip(c).to_owned())
            .collect();
        if line.starts_with('|')
            && !matches!(cells[0].as_str(), "Name" | "")
            && !cells[0].starts_with(":-")
        {
            out.push(cells);
        }
    }
    out
}

/// A table's note as plain text (it may hold HTML, links and code marks).
fn note(cell: &str) -> String {
    let text = HTML.replace_all(cell, " ");
    let text = link_text(&text);
    let text = TICKS.replace_all(&text, "");
    values::strip(&SPACES.replace_all(&text, " ")).to_owned()
}

/// {bits: url} of the trusted files linked in a text, later ones replacing earlier ones of the same bits.
fn files_in(text: &str) -> Map<String, Value> {
    let mut files = Map::new();
    for found in FILE.captures_iter(text) {
        if source(&found[1]).is_some() {
            files.insert(found[3].to_owned(), json!(found[1].to_owned()));
        }
    }
    files
}

/// The engine-wide mods' per-game entries, in ENGINES order.
fn engine_mods(text: &str) -> Vec<Value> {
    let Some((_, part)) = text.split_once("\n## Multi-Game Mods") else {
        return vec![];
    };
    let part = TOP_HEAD.splitn(part, 2).next().unwrap_or("");
    let mut found: Vec<(String, Vec<Value>)> = vec![];
    for section in ENGINE_HEAD.split(part).skip(1) {
        let before = section.split('[').next().unwrap_or("");
        // shortcut: a section starting with "[" raised IndexError in Python; the wiki never has one
        let engine = values::splitlines(before)
            .first()
            .map_or("", |l| values::strip(l))
            .to_owned();
        let head = section.split("\n|").next().unwrap_or("");
        let files = files_in(head);
        if !ENGINES.contains(&engine.as_str()) || files.is_empty() {
            continue;
        }
        let author = files
            .values()
            .next()
            .and_then(|u| source_of(Some(u)))
            .map(|s| s.0)
            .unwrap_or_default();
        if !found.iter().any(|(e, _)| *e == engine) {
            found.push((engine.clone(), vec![]));
        }
        let rows_of = &mut found
            .iter_mut()
            .find(|(e, _)| *e == engine)
            .expect("added above")
            .1;
        for cells in rows(section) {
            let name = values::strip(&link_text(&cells[0])).to_owned();
            let note = cells.get(2).map_or(String::new(), |c| note(c));
            let status = cells.get(1).map_or("other", |c| status(c).0);
            if name.is_empty() {
                continue;
            }
            let mut row = Map::new();
            row.insert("name".into(), json!(format!("{name} ({engine})")));
            row.insert("maintainer".into(), json!(author));
            row.insert("status".into(), json!(status));
            row.insert("note".into(), json!(note));
            row.insert("engine".into(), json!(engine));
            row.insert("page".into(), json!(WIKI_PAGE));
            let mut by_hand = BY_HAND.is_match(&note);
            if engine == "Unreal Engine Extended" && note.to_lowercase().starts_with("engine.ini") {
                row.insert("engine_ini".into(), Value::Object(engine_ini(&note)));
                by_hand = BY_HAND.is_match(&ENGINE_INI_WORD.replace_all(&note, ""));
            }
            if row.contains_key("engine_ini") || UPGRADE_OFF.is_match(&note) {
                // Upgrade Path: Off (the HDR path)
                row.insert("settings".into(), json!({"renodx": {"Set_Path": "0"}}));
            }
            let installable = status == "working" && !by_hand;
            let files = if installable {
                files.clone()
            } else {
                Map::new()
            };
            row.insert("files".into(), Value::Object(files));
            rows_of.push(Value::Object(row));
        }
    }
    ENGINES
        .iter()
        .flat_map(|engine| {
            found
                .iter()
                .filter(|(e, _)| e == engine)
                .flat_map(|(_, rows)| rows.clone())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Mods of the main list, then the engine-wide mods' entries: {name, maintainer, status: working|wip|other, note,
/// files: {"64"|"32": url}, page, engine?}.
pub fn parse(text: &str) -> Result<Vec<Value>, Error> {
    let Some((_, section)) = text.split_once("\n# List") else {
        return Err(error(
            "The RenoDX mod list has a layout this plugin does not understand.",
        ));
    };
    let section = LIST_HEAD.splitn(section, 2).next().unwrap_or("");
    let mut mods = vec![];
    for cells in rows(section) {
        if cells.len() < 4 {
            continue;
        }
        let name = values::strip(&link_text(&cells[0])).to_owned();
        let files = files_in(&cells[2]);
        // badges are images inside links: [![Nexus Mods](badge)](page); a file from an unknown author is a link only
        let page = BADGE
            .captures_iter(&cells[2])
            .map(|m| m[1].to_owned())
            .find(|url| {
                !url.contains("img.shields.io")
                    && !url.ends_with(".addon64")
                    && !url.ends_with(".addon32")
            })
            .filter(|url| !url.is_empty())
            .or_else(|| {
                FILE.captures_iter(&cells[2])
                    .map(|m| m[1].to_owned())
                    .find(|url| source(url).is_none())
            })
            .unwrap_or_default();
        let (status, note) = status(&cells[3]);
        if !name.is_empty() {
            mods.push(
                json!({"name": name, "maintainer": cells[1], "status": status, "note": note,
                             "files": files, "page": page}),
            );
        }
    }
    if mods.is_empty() {
        return Err(error("The RenoDX mod list is empty."));
    }
    mods.extend(engine_mods(text));
    Ok(mods)
}

pub async fn fetch_list(cancel: &Cancel) -> Result<Vec<Value>, Error> {
    let options = Options {
        limit: MAX_LIST,
        cancel: Some(cancel.clone()),
        ..Options::hosts(&["raw.githubusercontent.com"])
    };
    let data = dk::net::get(LIST_URL, None, &options)
        .await
        .map_err(|e| error(format!("Could not load the RenoDX mod list: {e}.")))?;
    let text = String::from_utf8_lossy(&data).into_owned();
    dk::blocking(move || parse(&text)).await
}

/// A mod's name as text ("" when the saved list holds something else).
pub fn name_of(m: &Value) -> &str {
    m.get("name").and_then(Value::as_str).unwrap_or("")
}

/// The mods (their indices) by key and by base_key, for `find`: built once per list, not once per game.
pub struct Index(
    std::collections::HashMap<String, Vec<usize>>,
    std::collections::HashMap<String, Vec<usize>>,
);

pub fn index(mods: &[Value]) -> Index {
    let mut tables = Index(Default::default(), Default::default());
    for (i, m) in mods.iter().enumerate() {
        let name = name_of(m);
        for (table, k) in [(&mut tables.0, key(name)), (&mut tables.1, base_key(name))] {
            if !k.is_empty() {
                table.entry(k).or_default().push(i);
            }
        }
    }
    tables
}

/// The mod for a game name: the same name first, then the same name without bracketed parts; one that can be
/// installed from here wins. Its index in mods.
pub fn find(name: &str, mods: &[Value], tables: &Index) -> Option<usize> {
    let mut found: Vec<usize> = vec![];
    for (table, k) in [(&tables.0, key(name)), (&tables.1, base_key(name))] {
        let more: Vec<usize> = table
            .get(&k)
            .into_iter()
            .flatten()
            .copied()
            .filter(|i| !found.iter().any(|f| mods[*f] == mods[*i]))
            .collect();
        found.extend(more);
    }
    found
        .iter()
        .copied()
        .find(|i| mods[*i].get("files").is_some_and(values::truthy))
        .or_else(|| found.first().copied())
}

/// `urllib.parse.quote(text, safe='')`.
fn quote(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// (address, size, SHA-256) of a release asset, asked from GitHub.
async fn asset(
    found: &(String, String, String, String),
    cancel: &Cancel,
) -> Result<(String, u64, String), Error> {
    let (author, repo, tag, _) = found;
    let api = format!(
        "https://api.github.com/repos/{author}/{repo}/releases/tags/{}",
        quote(tag)
    );
    let options = Options {
        limit: MAX_RELEASE,
        redirects: Redirects::Never,
        headers: vec![("Accept".into(), "application/vnd.github+json".into())],
        cancel: Some(cancel.clone()),
        ..Options::hosts(&["api.github.com"])
    };
    let data = match dk::net::get(&api, None, &options).await {
        Ok(data) => data,
        Err(e) if e.status == Some(404) => {
            return Err(error(format!(
                "{author} has no RenoDX release named {tag} on GitHub; install the mod by hand."
            )));
        }
        Err(e) => {
            return Err(error(format!(
                "GitHub could not describe the RenoDX release of {author}: {e}."
            )));
        }
    };
    described(&data, found)
}

/// (address, size, SHA-256) of a release asset as GitHub describes it.
fn described(
    data: &[u8],
    found: &(String, String, String, String),
) -> Result<(String, u64, String), Error> {
    let (author, repo, tag, name) = found;
    let release = dk::json::parse(data, Some(&dk::json::require_object))
        .map_err(|_| error("GitHub returned an unreadable RenoDX release."))?;
    let url = format!("https://github.com/{author}/{repo}/releases/download/{tag}/{name}");
    let assets: Vec<&Map<String, Value>> = match release.get("assets") {
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(Value::as_object)
            .filter(|a| a.get("name").and_then(Value::as_str) == Some(name))
            .collect(),
        _ => vec![], // shortcut: GitHub always sends a list; Python iterated anything else it got
    };
    let empty = Map::new();
    let asset = if assets.len() == 1 { assets[0] } else { &empty };
    let digest_text = asset.get("digest").map_or("None".into(), values::str_of);
    let digest = DIGEST.captures(&digest_text);
    // `type(size) is int`: a JSON integer, not a bool or a float
    let size = asset
        .get("size")
        .filter(|v| v.is_i64() || v.is_u64())
        .and_then(Value::as_i64);
    if let Some(size) = size
        && size > MAX_ADDON
    {
        return Err(error(format!(
            "{name} is {} MB, more than the {} MB a RenoDX mod may have here; install the mod by hand.",
            size >> 20,
            MAX_ADDON >> 20
        )));
    }
    let address = asset.get("browser_download_url");
    let address_text = address.map_or("None".into(), values::str_of);
    let (Some(digest), Some(size)) = (digest, size.filter(|s| *s > 0)) else {
        return Err(not_vouched(name, author));
    };
    if asset.get("state") != Some(&json!("uploaded"))
        || address_text.to_lowercase() != url.to_lowercase()
    {
        return Err(not_vouched(name, author));
    }
    Ok((address_text, size as u64, digest[1].to_lowercase()))
}

fn not_vouched(name: &str, author: &str) -> Error {
    error(format!(
        "{name} is not in {author}'s release with a SHA-256 from GitHub; install the mod by hand."
    ))
}

/// Whether the file is the add-on with this SHA-256 and bitness.
fn is_current(path: &Path, sha256: &str, bits: u32) -> bool {
    dk::fs::sha256_file(path).is_ok_and(|s| s == sha256)
        && pe_info(path).map(|i| i.bits) == Some(bits)
}

/// Fetch a mod's add-on for one bitness into folder, from its author's GitHub release and checked against the SHA-256
/// GitHub reports for it; returns its path.
pub async fn download(
    mod_: &Value,
    bits: u32,
    folder: &Path,
    cancel: &Cancel,
) -> Result<PathBuf, Error> {
    let name = values::str_of(mod_.get("name").unwrap_or(&Value::Null));
    let files = mod_
        .get("files")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let url = files.get(&bits.to_string()).filter(|u| values::truthy(u));
    let Some(url) = url else {
        let mut sizes: Vec<&String> = files.keys().collect();
        sizes.sort();
        let have: Vec<String> = sizes.iter().map(|b| format!("{b}-bit")).collect();
        let have = match have.is_empty() {
            true => "no direct download".to_owned(),
            false => have.join(" and "),
        };
        return Err(error(format!(
            "{name}: the RenoDX list has {have}, but this game is {bits}-bit."
        )));
    };
    // a list saved by an older version can still hold one
    let Some(found) = source_of(Some(url)) else {
        return Err(error(format!(
            "{name} is not from a RenoDX author this plugin knows; install it by hand."
        )));
    };
    let (address, size, sha256) = asset(&found, cancel).await?;
    std::fs::create_dir_all(folder)?;
    let path = folder.join(&found.3);
    // already the newest snapshot (an engine-wide mod is shared by many games): no second download; hashed off the
    // thread that answers the panel
    let (cached, want) = (path.clone(), sha256.clone());
    let current = tokio::task::spawn_blocking(move || is_current(&cached, &want, bits))
        .await
        .map_err(|e| Error::new("PanicException", e.to_string()))?;
    if current {
        return Ok(path);
    }
    // a failed update keeps the copy that worked; a name of its own, as games sharing the mod may fetch it at once
    let new = folder.join(format!("{}.{}.new", found.3, dk::fs::token(6)));
    let options = Options {
        limit: size as usize,
        deadline: dk::net::MAX_DEADLINE,
        cancel: Some(cancel.clone()),
        ..Options::hosts(dk::update::ASSET_HOSTS)
    };
    dk::net::download(&address, &new, Some(&sha256), &options, None)
        .await
        .map_err(|e| error(format!("The RenoDX mod could not be downloaded: {e}.")))?;
    if pe_info(&new).map(|i| i.bits) != Some(bits) {
        std::fs::remove_file(&new)?;
        return Err(error(format!(
            "The RenoDX download for {name} is not a {bits}-bit add-on."
        )));
    }
    std::fs::rename(&new, &path)?;
    Ok(path)
}

#[cfg(test)]
mod tests;
