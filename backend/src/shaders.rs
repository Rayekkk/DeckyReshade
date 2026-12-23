// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! Shader packages, from the same list ReShade's own installer offers (EffectPackages.ini in crosire/reshade-shaders).
//!
//! The layout is the official installer's: one Shaders and one Textures folder shared by all packages, a package with
//! an InstallPath subfolder (OtisFX, Depth3D, ...) inside it. Every game's ReShade.ini points at these two folders, so
//! one download serves all games. index.json remembers which files each package brought, so a package can be removed
//! without taking files another package still needs.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use dk::Error;
use dk::net::{Cancel, Options};
use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const LIST_URL: &str =
    "https://raw.githubusercontent.com/crosire/reshade-shaders/list/EffectPackages.ini";
const LIST_HOSTS: &[&str] = &["raw.githubusercontent.com"];
/// `github.com/<repo>/archive/...` redirects to codeload
const ARCHIVE_HOSTS: &[&str] = &["github.com", "codeload.github.com"];
const MAX_LIST: usize = 1 << 20;
const MAX_ARCHIVE: usize = 256 << 20;
const MAX_EXPANDED: u64 = 1 << 30;
const KEEP: [&str; 10] = [
    ".fx", ".fxh", ".h", ".hlsl", ".png", ".jpg", ".jpeg", ".dds", ".bmp", ".tga",
];

static SAFE_PART: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[^/\\:\x00]{1,128}\z").unwrap());
static NOT_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
static OPTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A([^=:\s]*(?:\s+[^=:\s]+)*)\s*([=:])\s*(.*)").unwrap());

/// One package of the list.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub description: String,
    pub url: String,
    /// on for a new user, as in ReShade's installer
    pub default: bool,
    pub required: bool,
    /// its folder inside Shaders, "" for the shared one
    pub shaders: String,
    /// and inside Textures
    pub textures: String,
    /// file names not to install, in lower case
    pub deny: Vec<String>,
}

/// index.json: package id -> the files it brought.
type Index = IndexMap<String, Vec<String>>;

/// A stable id for a package: 'SweetFX by CeeJay.dk' -> 'sweetfx-by-ceejay-dk'.
fn package_id(name: &str) -> String {
    let id = NOT_ID.replace_all(&name.to_lowercase(), "-").into_owned();
    let id: String = id.trim_matches('-').chars().take(64).collect();
    if id.is_empty() { "package".into() } else { id }
}

fn safe(part: &str) -> bool {
    SAFE_PART.is_match(part)
}

/// '.\reshade-shaders\Shaders\OtisFX' -> 'OtisFX'; '' for the shared folder itself or anything odd.
fn subfolder(install_path: &str, kind: &str) -> String {
    let path = install_path.replace('\\', "/");
    let parts: Vec<&str> = path
        .split('/')
        .filter(|p| !matches!(*p, "" | "."))
        .collect();
    let lower: Vec<String> = parts.iter().map(|p| p.to_lowercase()).collect();
    let Some(at) = lower.iter().position(|p| p == kind) else {
        return String::new();
    };
    let rest = &parts[at + 1..];
    match !rest.is_empty() && rest.iter().all(|p| safe(p) && *p != "..") {
        true => rest.join("/"),
        false => String::new(),
    }
}

/// Values of one section of an INI text.
type Section = IndexMap<String, String>;

/// An INI text as ReShade's list is written: `key=value` or `key: value`, comments with # or ;, and a value going on in
/// the lines below it that are indented deeper. Keys keep their case.
struct Ini {
    /// of the section DEFAULT: what the others fall back to
    defaults: Section,
    sections: Vec<Section>,
}

impl Ini {
    /// `None` for a text with a line that is neither a section, a value nor a comment, or a value outside any section.
    fn parse(text: &str) -> Option<Self> {
        // section -> key -> the lines of its value
        let mut sections: IndexMap<&str, IndexMap<&str, Vec<&str>>> =
            IndexMap::from([("DEFAULT", IndexMap::new())]);
        let (mut section, mut option) = (None::<usize>, None::<usize>);
        let mut indent = 0;
        for raw in text.split_inclusive('\n') {
            let line = raw.trim();
            let open = section.zip(option).map(|(s, o)| &mut sections[s][o]);
            if line.starts_with(['#', ';']) {
                continue;
            }
            if line.is_empty() {
                if let Some(value) = open {
                    value.push(""); // ends at the join, unless the value goes on
                }
                continue;
            }
            let at = raw.chars().take_while(|c| c.is_whitespace()).count();
            if let Some(value) = open
                && at > indent
            {
                value.push(line);
                continue;
            }
            indent = at;
            let header = line.strip_prefix('[').and_then(|l| l.rsplit_once(']'));
            if let Some((name, _)) = header.filter(|(name, _)| !name.is_empty()) {
                let entry = sections.entry(name);
                section = Some(entry.index());
                entry.or_default();
                option = None;
                continue;
            }
            let (_, [key, _, value]) = OPTION.captures(line)?.extract();
            if key.is_empty() {
                return None;
            }
            let entry = sections[section?].entry(key.trim_end());
            option = Some(entry.index());
            *entry.or_default() = vec![value.trim()];
        }
        let options = |lines: IndexMap<&str, Vec<&str>>| -> Section {
            let text = |lines: Vec<&str>| lines.join("\n").trim_end().to_owned();
            let options = lines.into_iter().map(|(k, v)| (k.to_owned(), text(v)));
            options.collect()
        };
        let mut sections = sections.into_values().map(options);
        Some(Ini {
            defaults: sections.next()?,
            sections: sections.collect(),
        })
    }

    fn get<'a>(&'a self, section: &'a Section, key: &str) -> &'a str {
        let value = section.get(key).or_else(|| self.defaults.get(key));
        value.map_or("", String::as_str)
    }
}

/// Packages in EffectPackages.ini order.
fn parse_list(text: &str) -> Result<Vec<Package>, Error> {
    let ini = Ini::parse(text)
        .ok_or_else(|| Error::refusal("The shader package list could not be read."))?;
    let (mut packages, mut seen) = (vec![], BTreeSet::new());
    for section in &ini.sections {
        let get = |key: &str| ini.get(section, key);
        let (name, url) = (get("PackageName").trim(), get("DownloadUrl").trim());
        if name.is_empty() || dk::net::check_url(url, Some(ARCHIVE_HOSTS)).is_err() {
            continue;
        }
        let id = package_id(name);
        if !seen.insert(id.clone()) {
            continue;
        }
        let deny = get("DenyEffectFiles").split(',').map(str::trim);
        packages.push(Package {
            id,
            name: name.to_owned(),
            description: get("PackageDescription").trim().to_owned(),
            url: url.to_owned(),
            default: get("Enabled") == "1",
            required: get("Required") == "1",
            shaders: subfolder(get("InstallPath"), "shaders"),
            textures: subfolder(get("TextureInstallPath"), "textures"),
            deny: deny
                .filter(|f| !f.is_empty())
                .map(str::to_lowercase)
                .collect(),
        });
    }
    if packages.is_empty() {
        return Err(Error::refusal("The shader package list is empty."));
    }
    Ok(packages)
}

pub async fn fetch_list(cancel: &Cancel) -> Result<Vec<Package>, Error> {
    let options = Options {
        limit: MAX_LIST,
        cancel: Some(cancel.clone()),
        ..Options::hosts(LIST_HOSTS)
    };
    let data = dk::net::get(LIST_URL, None, &options)
        .await
        .map_err(|e| Error::refusal(format!("Could not load the shader package list: {e}.")))?;
    parse_list(&String::from_utf8_lossy(&data))
}

/// Where an archive entry goes ('Shaders/...' or 'Textures/...'), or `None` to skip it.
fn destination(member: &str, package: &Package) -> Option<String> {
    let parts: Vec<&str> = member.split('/').skip(1).collect(); // GitHub archives wrap everything in <repo>-<branch>/
    if parts.is_empty() || !parts.iter().all(|p| safe(p) && !matches!(*p, "." | "..")) {
        return None;
    }
    let name = parts[parts.len() - 1].to_lowercase();
    if !KEEP.iter().any(|k| name.ends_with(k)) || package.deny.contains(&name) {
        return None;
    }
    let lower: Vec<String> = parts[..parts.len() - 1]
        .iter()
        .map(|p| p.to_lowercase())
        .collect();
    let (kind, rest) = ["shaders", "textures"]
        .iter()
        .find_map(|kind| {
            lower
                .iter()
                .position(|p| p == kind)
                .map(|at| (*kind, &parts[at + 1..]))
        })
        .unwrap_or(("shaders", &parts[..]));
    let mut out = match kind {
        "shaders" => vec!["Shaders", &package.shaders],
        _ => vec!["Textures", &package.textures],
    };
    out.retain(|part| !part.is_empty());
    out.extend(rest.iter().copied());
    Some(out.join("/"))
}

fn check_index(index: &Value) -> Result<(), String> {
    dk::json::require_object(index)?;
    let index = Index::deserialize(index);
    index.map(drop).map_err(|_| "not a shader index".into())
}

fn load_index(root: &Path) -> Index {
    let options = dk::fs::Json {
        validate: Some(&check_index),
        ..Default::default()
    };
    // unreadable: no packages listed; their files stay until it can be read again
    let index = dk::fs::read_json(&root.join("index.json"), json!({}), &options);
    index
        .ok()
        .and_then(|index| Index::deserialize(index).ok())
        .unwrap_or_default()
}

fn save_index(root: &Path, index: &Index) -> Result<(), Error> {
    dk::fs::write_json(&root.join("index.json"), &json!(index), &Default::default())?;
    Ok(())
}

pub fn installed(root: &Path) -> Vec<String> {
    let mut ids: Vec<String> = load_index(root).into_keys().collect();
    ids.sort();
    ids
}

fn under(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_owned(), |p, part| p.join(part))
}

/// Files in one package; the largest on ReShade's list has 228.
const MAX_MEMBERS: usize = 4096;

/// The archive's wanted entries unpacked into `files`: their destinations, in archive order.
fn unpack(archive: &Path, files: &Path, package: &Package) -> Result<Vec<String>, Error> {
    unpack_within(archive, files, package, MAX_EXPANDED)
}

fn unpack_within(
    archive: &Path,
    files: &Path,
    package: &Package,
    max_expanded: u64,
) -> Result<Vec<String>, Error> {
    let name = &package.name;
    let unreadable = || Error::refusal(format!("{name} is not a readable archive."));
    let mut zip = zip::ZipArchive::new(std::fs::File::open(archive)?).map_err(|_| unreadable())?;
    if zip.len() > MAX_MEMBERS {
        return Err(Error::refusal(format!(
            "{name} has too many archive entries."
        )));
    }
    let (mut out, mut seen, mut total) = (vec![], BTreeSet::new(), 0u64);
    let mut buf = vec![0u8; 1 << 16];
    for i in 0..zip.len() {
        let mut member = zip.by_index(i).map_err(|_| unreadable())?;
        let rel = match member.is_dir() {
            true => None,
            false => destination(&member.name().map_err(|_| unreadable())?, package),
        };
        let Some(rel) = rel else { continue };
        let dst = under(files, &rel);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::File::create(&dst)?;
        loop {
            let n = member.read(&mut buf).map_err(|_| unreadable())?;
            if n == 0 {
                break;
            }
            total = total.saturating_add(n as u64);
            if total > max_expanded {
                return Err(Error::refusal(format!(
                    "{name} expands beyond the size limit."
                )));
            }
            std::io::Write::write_all(&mut file, &buf[..n])?;
        }
        file.sync_all()?; // or a power cut could leave an installed effect empty
        if seen.insert(rel.clone()) {
            out.push(rel);
        }
    }
    Ok(out)
}

/// In a package's .part folder once it is unpacked whole: its files, for `finish`.
const UNPACKED: &str = "unpacked.json";

/// Unpack a downloaded package and move its files into place.
fn put_in_place(root: &Path, part: &Path, archive: &Path, package: &Package) -> Result<(), Error> {
    let files = unpack(archive, &part.join("files"), package)?;
    if !files.iter().any(|f| f.to_lowercase().ends_with(".fx")) {
        return Err(Error::refusal(format!(
            "{} contains no effect files.",
            package.name
        )));
    }
    dk::fs::write_json(&part.join(UNPACKED), &json!(files), &Default::default())?;
    move_in(root, part, &package.id, &files)
}

/// Move a package's unpacked files into root/Shaders and root/Textures; files only its previous version had are
/// deleted. Can be done again after it was cut off anywhere.
fn move_in(root: &Path, part: &Path, id: &str, files: &[String]) -> Result<(), Error> {
    let mut index = load_index(root);
    let new: BTreeSet<&String> = files.iter().collect();
    let before = index.get(id).cloned().unwrap_or_default();
    let stale: BTreeSet<String> = before.into_iter().filter(|f| !new.contains(f)).collect();
    // recorded before the files move in: an interrupted install leaves nothing removing the package would miss
    let mut all: Vec<String> = new
        .iter()
        .map(|f| (*f).clone())
        .chain(stale.iter().cloned())
        .collect();
    all.sort();
    all.dedup();
    index.insert(id.to_owned(), all);
    save_index(root, &index)?;
    for rel in files {
        let (from, dst) = (under(&part.join("files"), rel), under(root, rel));
        if !from.exists() && dst.exists() {
            continue; // moved before the cut
        }
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::rename(from, &dst)?;
    }
    let mut sorted = files.to_vec();
    sorted.sort();
    index.insert(id.to_owned(), sorted);
    drop_files(root, &stale, &index);
    save_index(root, &index)?;
    Ok(())
}

/// The rest of an install that was cut off while its files were moved in; `part`: its folder, left from then.
pub fn finish(part: &Path) -> Result<(), Error> {
    let name = part.file_name().unwrap_or_default().to_string_lossy();
    let id = name.strip_prefix('.').and_then(|n| n.strip_suffix(".part"));
    let (Some(id), Some(root)) = (id, part.parent()) else {
        return Ok(());
    };
    let unpacked = std::fs::read(part.join(UNPACKED)).unwrap_or_default();
    // cut off before it was unpacked: nothing was moved
    let Ok(files) = serde_json::from_slice::<Vec<String>>(&unpacked) else {
        return Ok(());
    };
    move_in(root, part, id, &files)?;
    info!("shader package {id}: the interrupted install is complete now");
    Ok(())
}

/// Download one package and put its files into root/Shaders and root/Textures. The archive is checked
/// and unpacked to a temp folder first, so a failed download changes nothing.
pub async fn install(root: &Path, package: &Package, cancel: &Cancel) -> Result<(), Error> {
    let name = &package.name;
    let part = root.join(format!(".{}.part", package.id));
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir(&part)?;
    let archive = part.join("package.zip");
    let result = async {
        let options = Options {
            limit: MAX_ARCHIVE,
            deadline: dk::net::MAX_DEADLINE,
            cancel: Some(cancel.clone()),
            ..Options::hosts(ARCHIVE_HOSTS)
        };
        dk::net::download(&package.url, &archive, None, &options, None)
            .await
            .map_err(|e| Error::refusal(format!("{name} could not be downloaded: {e}.")))?;
        let (root, part) = (root.to_owned(), part.clone());
        let (archive, package) = (archive.clone(), package.clone());
        dk::blocking(move || put_in_place(&root, &part, &archive, &package)).await
    }
    .await;
    let _ = std::fs::remove_dir_all(&part);
    result.map_err(|e| match e.is_os() {
        true => Error::refusal(format!("{name} could not be saved ({}).", e.shown())),
        false => e,
    })
}

/// Delete files no installed package lists any more.
fn drop_files(root: &Path, files: &BTreeSet<String>, index: &Index) {
    let still: BTreeSet<&String> = index.values().flatten().collect();
    for rel in files {
        if still.contains(rel) || rel.split('/').any(|p| p == "..") {
            continue;
        }
        let _ = std::fs::remove_file(under(root, rel)); // already gone, or left for the next update to overwrite
    }
}

pub fn remove(root: &Path, id: &str) -> Result<(), Error> {
    let part = root.join(format!(".{id}.part"));
    // left by an install that could not be finished: the next start would put the package back
    if let Err(e) = std::fs::remove_file(part.join(UNPACKED))
        && e.kind() != std::io::ErrorKind::NotFound
    {
        return Err(e.into());
    }
    let _ = std::fs::remove_dir_all(part); // the rest installs nothing
    let mut index = load_index(root);
    let Some(files) = index.shift_remove(id) else {
        return Ok(());
    };
    drop_files(root, &files.into_iter().collect(), &index);
    save_index(root, &index)
}

#[cfg(test)]
mod tests;
