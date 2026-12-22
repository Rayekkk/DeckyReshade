// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! RenoDX: per-game HDR mods that run as ReShade add-ons (github.com/clshortfuse/renodx).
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
//! for that release asset and is a Windows DLL of the expected bitness.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use dk::Error;
use dk::net::{Cancel, Options, Redirects};
use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use crate::games::pe_info;
use crate::install::IniValues;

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

/// One mod of the list, as it is saved too (renodx.json).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mod {
    pub name: String,
    pub maintainer: String,
    /// working, wip or other
    pub status: String,
    pub note: String,
    /// for one game of an engine-wide mod
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    pub page: String,
    /// values for the game's Engine.ini
    #[serde(skip_serializing_if = "IndexMap::is_empty")]
    pub engine_ini: IniValues,
    /// values for ReShade.ini
    #[serde(skip_serializing_if = "IndexMap::is_empty")]
    pub settings: IniValues,
    /// "64" and "32" -> address of the file
    pub files: IndexMap<String, String>,
}

impl Mod {
    /// The file for programs of this bitness.
    pub fn file(&self, bits: u32) -> Option<&String> {
        let file = self.files.get(&bits.to_string());
        file.filter(|url| !url.is_empty())
    }
}

/// A saved list: what is no mod, or not the way this plugin saves one, is left out, and so is every file that is not
/// from a known author (a list saved by an older version can still hold one).
pub fn saved(list: &Value) -> Vec<Mod> {
    let mods = list.as_array().into_iter().flatten();
    let known = |url: &Value| url.as_str().and_then(source).is_some();
    mods.filter_map(|m| {
        let mut m = m.as_object()?.clone();
        if let Some(Value::Object(files)) = m.get_mut("files") {
            files.retain(|_, url| known(url));
        }
        Mod::deserialize(Value::Object(m)).ok()
    })
    .collect()
}

fn ini_values(values: &[(&str, &[(&str, &str)])]) -> IniValues {
    let keys = |keys: &[(&str, &str)]| {
        let keys = keys.iter().map(|(k, v)| (k.to_string(), v.to_string()));
        keys.collect()
    };
    let sections = values.iter().map(|(s, k)| (s.to_string(), keys(k)));
    sections.collect()
}

/// Unreal Engine Extended's Engine.ini for HDR, as its wiki section gives it (the LUT line: real-time sliders on
/// UE 5.3+).
fn engine_ini_all() -> IniValues {
    ini_values(&[
        (
            "SystemSettings",
            &[
                ("r.AllowHDR", "1"),
                ("r.HDR.EnableHDROutput", "1"),
                ("r.HDR.Display.OutputDevice", "3"),
                ("r.HDR.Display.ColorGamut", "2"),
                ("r.HDR.UI.CompositeMode", "1"),
            ],
        ),
        (
            "/Script/Engine.RendererSettings",
            &[("r.LUT.UpdateEveryFrame", "1")],
        ),
    ])
}

/// The Engine.ini values a game's note asks for (all of `engine_ini_all`, or only the ones after "Only add").
fn engine_ini(note: &str) -> IniValues {
    let lowered = note.to_lowercase();
    let Some(at) = lowered.find("only add") else {
        return engine_ini_all();
    };
    // counted in characters: lower case can take more bytes
    let skip = lowered[..at].chars().count();
    let rest: String = note.chars().skip(skip).collect();
    let all = engine_ini_all();
    let mut values = IniValues::new();
    for found in CVAR.captures_iter(&rest) {
        let (name, value) = (&found[1], &found[2]);
        let section = all.iter().find(|(_, keys)| keys.contains_key(name));
        let section = section.map_or("SystemSettings", |(section, _)| section);
        let keys = values.entry(section.to_owned()).or_default();
        keys.insert(name.to_owned(), value.to_owned());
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

/// A mod's file in a GitHub release.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub author: String,
    repo: String,
    tag: String,
    file: String,
}

/// The file a known author publishes on GitHub; None for any other address.
pub fn source(url: &str) -> Option<Source> {
    let (author, repo, tag, file) = if let Some(m) = PAGES.captures(url) {
        let (_, [author, repo, file]) = m.extract();
        (author, repo, "snapshot", file)
    } else {
        let (_, [author, repo, tag, file]) = RELEASE.captures(url)?.extract();
        (author, repo, tag, file)
    };
    let known = AUTHORS.contains(&author.to_lowercase().as_str());
    known.then(|| Source {
        author: author.to_owned(),
        repo: repo.to_owned(),
        tag: tag.to_owned(),
        file: file.to_owned(),
    })
}

/// Where a mod's file comes from, shown before it is installed: 'github.com/mqhaji', or '' for none.
pub fn host(url: Option<&String>) -> String {
    let source = url.and_then(|url| source(url));
    source.map_or(String::new(), |s| format!("github.com/{}", s.author))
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
    ("other", plain.trim().to_owned())
}

/// The cells of a Markdown table's rows, without its header and alignment lines.
fn rows(section: &str) -> Vec<Vec<String>> {
    let mut out = vec![];
    for line in section.lines() {
        let cells: Vec<String> = line
            .trim()
            .trim_matches('|')
            .split('|')
            .map(|c| c.trim().to_owned())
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
    SPACES.replace_all(&text, " ").trim().to_owned()
}

/// {bits: url} of the trusted files linked in a text, later ones replacing earlier ones of the same bits.
fn files_in(text: &str) -> IndexMap<String, String> {
    let mut files = IndexMap::new();
    for found in FILE.captures_iter(text) {
        if source(&found[1]).is_some() {
            files.insert(found[3].to_owned(), found[1].to_owned());
        }
    }
    files
}

/// The engine-wide mods' per-game entries, in ENGINES order.
fn engine_mods(text: &str) -> Vec<Mod> {
    let Some((_, part)) = text.split_once("\n## Multi-Game Mods") else {
        return vec![];
    };
    let part = TOP_HEAD.splitn(part, 2).next().unwrap_or("");
    let mut mods: Vec<(usize, Mod)> = vec![];
    for section in ENGINE_HEAD.split(part).skip(1) {
        let title = section.split('[').next().unwrap_or("");
        let title = title.lines().next().unwrap_or("").trim();
        let head = section.split("\n|").next().unwrap_or("");
        let files = files_in(head);
        let engine = ENGINES.iter().position(|engine| *engine == title);
        let author = files.values().next().and_then(|url| source(url));
        let (Some(engine), Some(author)) = (engine, author) else {
            continue;
        };
        for cells in rows(section) {
            let name = link_text(&cells[0]).trim().to_owned();
            let note = cells.get(2).map_or(String::new(), |c| note(c));
            let status = cells.get(1).map_or("other", |c| status(c).0);
            if name.is_empty() {
                continue;
            }
            let mut by_hand = BY_HAND.is_match(&note);
            let mut values = IniValues::new();
            if engine == 0 && note.to_lowercase().starts_with("engine.ini") {
                values = engine_ini(&note);
                by_hand = BY_HAND.is_match(&ENGINE_INI_WORD.replace_all(&note, ""));
            }
            // Upgrade Path: Off (the HDR path)
            let settings = match !values.is_empty() || UPGRADE_OFF.is_match(&note) {
                true => ini_values(&[("renodx", &[("Set_Path", "0")])]),
                false => IniValues::new(),
            };
            let installable = status == "working" && !by_hand;
            let one = Mod {
                name: format!("{name} ({title})"),
                maintainer: author.author.clone(),
                status: status.to_owned(),
                note,
                engine: Some(title.to_owned()),
                page: WIKI_PAGE.to_owned(),
                engine_ini: values,
                settings,
                files: match installable {
                    true => files.clone(),
                    false => IndexMap::new(),
                },
            };
            mods.push((engine, one));
        }
    }
    mods.sort_by_key(|(engine, _)| *engine); // the games of each stay in the wiki's order
    mods.into_iter().map(|(_, one)| one).collect()
}

/// Mods of the main list, then the engine-wide mods' entries.
pub fn parse(text: &str) -> Result<Vec<Mod>, Error> {
    let Some((_, section)) = text.split_once("\n# List") else {
        return Err(Error::refusal(
            "The RenoDX mod list has a layout this plugin does not understand.",
        ));
    };
    let section = LIST_HEAD.splitn(section, 2).next().unwrap_or("");
    let mut mods = vec![];
    for cells in rows(section) {
        if cells.len() < 4 {
            continue;
        }
        let name = link_text(&cells[0]).trim().to_owned();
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
            mods.push(Mod {
                name,
                maintainer: cells[1].clone(),
                status: status.to_owned(),
                note,
                page,
                files,
                ..Default::default()
            });
        }
    }
    if mods.is_empty() {
        return Err(Error::refusal("The RenoDX mod list is empty."));
    }
    mods.extend(engine_mods(text));
    Ok(mods)
}

pub async fn fetch_list(cancel: &Cancel) -> Result<Vec<Mod>, Error> {
    let options = Options {
        limit: MAX_LIST,
        cancel: Some(cancel.clone()),
        ..Options::hosts(&["raw.githubusercontent.com"])
    };
    let data = dk::net::get(LIST_URL, None, &options)
        .await
        .map_err(|e| Error::refusal(format!("Could not load the RenoDX mod list: {e}.")))?;
    let text = String::from_utf8_lossy(&data).into_owned();
    dk::blocking(move || parse(&text)).await
}

/// The mods (their indices) by key and by base_key, for `find`: built once per list, not once per game.
pub struct Index(
    std::collections::HashMap<String, Vec<usize>>,
    std::collections::HashMap<String, Vec<usize>>,
);

pub fn index(mods: &[Mod]) -> Index {
    let mut tables = Index(Default::default(), Default::default());
    for (i, m) in mods.iter().enumerate() {
        let keys = [
            (&mut tables.0, key(&m.name)),
            (&mut tables.1, base_key(&m.name)),
        ];
        for (table, k) in keys {
            if !k.is_empty() {
                table.entry(k).or_default().push(i);
            }
        }
    }
    tables
}

/// The mod for a game name: the same name first, then the same name without bracketed parts; one that can be
/// installed from here wins. Its index in mods.
pub fn find(name: &str, mods: &[Mod], tables: &Index) -> Option<usize> {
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
        .find(|i| !mods[*i].files.is_empty())
        .or_else(|| found.first().copied())
}

/// A text as one part of an address.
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
async fn asset(found: &Source, cancel: &Cancel) -> Result<(String, u64, String), Error> {
    let Source {
        author, repo, tag, ..
    } = found;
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
            return Err(Error::refusal(format!(
                "{author} has no RenoDX release named {tag} on GitHub; install the mod by hand."
            )));
        }
        Err(e) => {
            return Err(Error::refusal(format!(
                "GitHub could not describe the RenoDX release of {author}: {e}."
            )));
        }
    };
    described(&data, found)
}

/// (address, size, SHA-256) of a release asset as GitHub describes it.
fn described(data: &[u8], found: &Source) -> Result<(String, u64, String), Error> {
    let Source {
        author,
        repo,
        tag,
        file: name,
    } = found;
    let release = dk::json::parse(data, Some(&dk::json::require_object))
        .map_err(|_| Error::refusal("GitHub returned an unreadable RenoDX release."))?;
    let url = format!("https://github.com/{author}/{repo}/releases/download/{tag}/{name}");
    let assets: Vec<&Map<String, Value>> = match release.get("assets") {
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(Value::as_object)
            .filter(|a| a.get("name").and_then(Value::as_str) == Some(name))
            .collect(),
        _ => vec![],
    };
    let empty = Map::new();
    let asset = if assets.len() == 1 { assets[0] } else { &empty };
    let text = |key: &str| asset.get(key).and_then(Value::as_str).unwrap_or("");
    let digest = DIGEST.captures(text("digest"));
    let size = asset.get("size").and_then(Value::as_i64);
    if let Some(size) = size
        && size > MAX_ADDON
    {
        return Err(Error::refusal(format!(
            "{name} is {} MB, more than the {} MB a RenoDX mod may have here; install the mod by hand.",
            size >> 20,
            MAX_ADDON >> 20
        )));
    }
    let address = text("browser_download_url");
    let (Some(digest), Some(size)) = (digest, size.filter(|s| *s > 0)) else {
        return Err(not_vouched(name, author));
    };
    if text("state") != "uploaded" || address.to_lowercase() != url.to_lowercase() {
        return Err(not_vouched(name, author));
    }
    Ok((address.to_owned(), size as u64, digest[1].to_lowercase()))
}

fn not_vouched(name: &str, author: &str) -> Error {
    Error::refusal(format!(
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
    wanted: &Mod,
    bits: u32,
    folder: &Path,
    cancel: &Cancel,
) -> Result<PathBuf, Error> {
    let name = &wanted.name;
    let Some(url) = wanted.file(bits) else {
        let mut sizes: Vec<&String> = wanted.files.keys().collect();
        sizes.sort();
        let have: Vec<String> = sizes.iter().map(|b| format!("{b}-bit")).collect();
        let have = match have.is_empty() {
            true => "no direct download".to_owned(),
            false => have.join(" and "),
        };
        return Err(Error::refusal(format!(
            "{name}: the RenoDX list has {have}, but this game is {bits}-bit."
        )));
    };
    let Some(found) = source(url) else {
        return Err(Error::refusal(format!(
            "{name} is not from a RenoDX author this plugin knows; install it by hand."
        )));
    };
    let (address, size, sha256) = asset(&found, cancel).await?;
    std::fs::create_dir_all(folder)?;
    let path = folder.join(&found.file);
    // already the newest snapshot (an engine-wide mod is shared by many games): no second download; hashed off the
    // thread that answers the panel
    let (cached, want) = (path.clone(), sha256.clone());
    let current = dk::blocking(move || Ok(is_current(&cached, &want, bits))).await?;
    if current {
        return Ok(path);
    }
    // a failed update keeps the copy that worked; a name of its own, as games sharing the mod may fetch it at once
    let new = folder.join(format!("{}.{}.new", found.file, dk::fs::token(6)));
    let options = Options {
        limit: size as usize,
        deadline: dk::net::MAX_DEADLINE,
        cancel: Some(cancel.clone()),
        ..Options::hosts(dk::update::ASSET_HOSTS)
    };
    dk::net::download(&address, &new, Some(&sha256), &options, None)
        .await
        .map_err(|e| Error::refusal(format!("The RenoDX mod could not be downloaded: {e}.")))?;
    if pe_info(&new).map(|i| i.bits) != Some(bits) {
        std::fs::remove_file(&new)?;
        return Err(Error::refusal(format!(
            "The RenoDX download for {name} is not a {bits}-bit add-on."
        )));
    }
    std::fs::rename(&new, &path)?;
    Ok(path)
}

#[cfg(test)]
mod tests;
