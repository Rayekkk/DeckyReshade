// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! Shader packages, from the same list ReShade's own installer offers (EffectPackages.ini in crosire/reshade-shaders),
//! reshade_shaders.py.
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
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::py;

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
static OPTION: LazyLock<Regex> = LazyLock::new(|| {
    // configparser's OPTCRE with the delimiters = and :
    Regex::new(r"\A([^=:\s]*(?:\s+[^=:\s]+)*)\s*([=:])\s*(.*)").unwrap()
});

pub fn error(message: impl Into<String>) -> Error {
    Error::new("ShaderError", message)
}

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

/// An INI text read as Python's `configparser.ConfigParser(interpolation=None, strict=False)` with case kept:
/// sections in order with their options, the DEFAULT section apart. `None` where configparser raised.
struct Ini {
    defaults: Map<String, Value>,
    sections: Vec<(String, Map<String, Value>)>,
}

impl Ini {
    fn parse(text: &str) -> Option<Self> {
        enum At {
            None,
            Default,
            Section(usize),
        }
        let mut ini = Ini {
            defaults: Map::new(),
            sections: vec![],
        };
        let mut values: Vec<Vec<Vec<String>>> = vec![]; // per section, per option, its lines
        let mut default_values: Vec<Vec<String>> = vec![];
        let (mut at, mut option, mut indent_level, mut failed) =
            (At::None, None::<usize>, 0usize, false);
        let section_of = |at: &At| match at {
            At::Default => Some(usize::MAX),
            At::Section(i) => Some(*i),
            At::None => None,
        };
        for raw in text.split_inclusive('\n') {
            let trimmed = py::strip(raw);
            let clean = if trimmed.starts_with('#') || trimmed.starts_with(';') {
                ""
            } else {
                trimmed
            };
            if clean.is_empty() {
                // an empty line (not a comment) inside a value is kept, ended at the join
                if trimmed == clean
                    && let Some(o) = option
                {
                    match section_of(&at) {
                        Some(usize::MAX) => default_values[o].push(String::new()),
                        Some(s) => values[s][o].push(String::new()),
                        None => {}
                    }
                }
                continue;
            }
            let cur_indent = raw.chars().position(|c| !py::space(c)).unwrap_or(0);
            // a continuation line
            if let (Some(_), Some(o)) = (section_of(&at), option)
                && cur_indent > indent_level
            {
                match section_of(&at) {
                    Some(usize::MAX) => default_values[o].push(clean.to_owned()),
                    Some(s) => values[s][o].push(clean.to_owned()),
                    None => {}
                }
                continue;
            }
            indent_level = cur_indent;
            let header = clean
                .strip_prefix('[')
                .and_then(|rest| rest.rfind(']').map(|end| &rest[..end]))
                .filter(|h| !h.is_empty() && !h.contains('\n'));
            if let Some(name) = header {
                at = if let Some(i) = ini.sections.iter().position(|(n, _)| n == name) {
                    At::Section(i)
                } else if name == "DEFAULT" {
                    At::Default
                } else {
                    ini.sections.push((name.to_owned(), Map::new()));
                    values.push(vec![]);
                    At::Section(ini.sections.len() - 1)
                };
                option = None;
                continue;
            }
            let Some(s) = section_of(&at) else {
                return None; // MissingSectionHeaderError
            };
            let Some(found) = OPTION.captures(clean) else {
                failed = true; // ParsingError, raised at the end
                continue;
            };
            if found[1].is_empty() {
                failed = true;
            }
            let name = found[1].trim_end_matches(py::space).to_owned();
            let value = py::strip(&found[3]).to_owned();
            let options = match s {
                usize::MAX => &mut ini.defaults,
                s => &mut ini.sections[s].1,
            };
            let list = match s {
                usize::MAX => &mut default_values,
                s => &mut values[s],
            };
            let index = match options.keys().position(|k| *k == name) {
                Some(i) => {
                    list[i] = vec![value];
                    i
                }
                None => {
                    options.insert(name, Value::Null);
                    list.push(vec![value]);
                    list.len() - 1
                }
            };
            option = Some(index);
        }
        if failed {
            return None;
        }
        let join = |lines: &Vec<String>| json!(lines.join("\n").trim_end_matches(py::space));
        for (i, (_, v)) in ini.defaults.iter_mut().enumerate() {
            *v = join(&default_values[i]);
        }
        for (s, (_, options)) in ini.sections.iter_mut().enumerate() {
            for (i, (_, v)) in options.iter_mut().enumerate() {
                *v = join(&values[s][i]);
            }
        }
        Some(ini)
    }

    /// `parser[section].get(key, "")`.
    fn get(&self, section: &Map<String, Value>, key: &str) -> String {
        section
            .get(key)
            .or_else(|| self.defaults.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    }
}

/// `urllib.parse.urlsplit(url)`: (scheme, hostname).
fn urlsplit(url: &str) -> (String, Option<String>) {
    let url: String = url
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    let mut rest = url.as_str();
    let mut scheme = String::new();
    if let Some(i) = rest.find(':')
        && i > 0
        && rest.as_bytes()[0].is_ascii_alphabetic()
        && rest[..i]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        scheme = rest[..i].to_ascii_lowercase();
        rest = &rest[i + 1..];
    }
    let Some(after) = rest.strip_prefix("//") else {
        return (scheme, None);
    };
    let netloc = after.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let host = match host_port.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host_port.split(':').next().unwrap_or(""),
    };
    match host.is_empty() {
        true => (scheme, None),
        false => (scheme, Some(host.to_lowercase())),
    }
}

/// Packages in EffectPackages.ini order: {id, name, description, url, default, required, shaders, textures (subfolders),
/// deny: [file names]}.
fn parse_list(text: &str) -> Result<Vec<Value>, Error> {
    let ini =
        Ini::parse(text).ok_or_else(|| error("The shader package list could not be read."))?;
    let (mut packages, mut seen) = (vec![], BTreeSet::new());
    for (_, p) in &ini.sections {
        let name = py::strip(&ini.get(p, "PackageName")).to_owned();
        let url = py::strip(&ini.get(p, "DownloadUrl")).to_owned();
        let (scheme, host) = urlsplit(&url);
        if name.is_empty()
            || scheme != "https"
            || !host.is_some_and(|h| ARCHIVE_HOSTS.contains(&h.as_str()))
        {
            continue;
        }
        let id = package_id(&name);
        if !seen.insert(id.clone()) {
            continue;
        }
        let deny: Vec<String> = ini
            .get(p, "DenyEffectFiles")
            .split(',')
            .map(py::strip)
            .filter(|f| !f.is_empty())
            .map(str::to_lowercase)
            .collect();
        let has = |k: &str| p.get(k).or_else(|| ini.defaults.get(k)) == Some(&json!("1"));
        packages.push(json!({
            "id": id, "name": name, "description": py::strip(&ini.get(p, "PackageDescription")),
            "url": url, "default": has("Enabled"), "required": has("Required"),
            "shaders": subfolder(&ini.get(p, "InstallPath"), "shaders"),
            "textures": subfolder(&ini.get(p, "TextureInstallPath"), "textures"),
            "deny": deny,
        }));
    }
    if packages.is_empty() {
        return Err(error("The shader package list is empty."));
    }
    Ok(packages)
}

pub async fn fetch_list(cancel: &Cancel) -> Result<Vec<Value>, Error> {
    let options = Options {
        limit: MAX_LIST,
        cancel: Some(cancel.clone()),
        ..Options::hosts(LIST_HOSTS)
    };
    let data = dk::net::get(LIST_URL, None, &options)
        .await
        .map_err(|e| error(format!("Could not load the shader package list: {e}.")))?;
    parse_list(&String::from_utf8_lossy(&data))
}

fn text_of<'a>(package: &'a Value, key: &str) -> &'a str {
    package.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Where an archive entry goes ('Shaders/...' or 'Textures/...'), or `None` to skip it.
fn destination(member: &str, package: &Value) -> Option<String> {
    let parts: Vec<&str> = member.split('/').skip(1).collect(); // GitHub archives wrap everything in <repo>-<branch>/
    if parts.is_empty() || !parts.iter().all(|p| safe(p) && !matches!(*p, "." | "..")) {
        return None;
    }
    let name = parts[parts.len() - 1].to_lowercase();
    let denied = package
        .get("deny")
        .and_then(Value::as_array)
        .is_some_and(|d| d.iter().any(|f| f.as_str() == Some(name.as_str())));
    if !KEEP.iter().any(|k| name.ends_with(k)) || denied {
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
    let sub = text_of(package, kind);
    let mut out = vec![if kind == "shaders" {
        "Shaders"
    } else {
        "Textures"
    }];
    if !sub.is_empty() {
        out.push(sub);
    }
    out.extend(rest.iter().copied());
    Some(out.join("/"))
}

/// package id -> the files it brought (dk_fs's validate hook).
fn check_index(index: &Value) -> Result<(), String> {
    dk::json::require_object(index)?;
    let fine = index.as_object().is_some_and(|m| {
        m.values()
            .all(|v| v.as_array().is_some_and(|l| l.iter().all(Value::is_string)))
    });
    if fine {
        Ok(())
    } else {
        Err("not a shader index".into())
    }
}

fn load_index(root: &Path) -> Map<String, Value> {
    let options = dk::fs::Json {
        validate: Some(&check_index),
        ..Default::default()
    };
    match dk::fs::read_json(&root.join("index.json"), json!({}), &options) {
        Ok(Value::Object(index)) => index,
        // unreadable: no packages listed; their files stay until it can be read again
        _ => Map::new(),
    }
}

fn save_index(root: &Path, index: &Map<String, Value>) -> Result<(), Error> {
    dk::fs::write_json(
        &root.join("index.json"),
        &Value::Object(index.clone()),
        &Default::default(),
    )?;
    Ok(())
}

pub fn installed(root: &Path) -> Vec<String> {
    let mut ids: Vec<String> = load_index(root).keys().cloned().collect();
    ids.sort();
    ids
}

fn listed(index: &Map<String, Value>, id: &str) -> Vec<String> {
    index
        .get(id)
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn under(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_owned(), |p, part| p.join(part))
}

/// Files in one package; the largest on ReShade's list has 228.
const MAX_MEMBERS: usize = 4096;

/// The archive's wanted entries unpacked into `files`: their destinations, in archive order.
fn unpack(archive: &Path, files: &Path, package: &Value, name: &str) -> Result<Vec<String>, Error> {
    unpack_within(archive, files, package, name, MAX_EXPANDED)
}

fn unpack_within(
    archive: &Path,
    files: &Path,
    package: &Value,
    name: &str,
    max_expanded: u64,
) -> Result<Vec<String>, Error> {
    let unreadable = || error(format!("{name} is not a readable archive."));
    let mut zip = zip::ZipArchive::new(std::fs::File::open(archive)?).map_err(|_| unreadable())?;
    if zip.len() > MAX_MEMBERS {
        return Err(error(format!("{name} has too many archive entries.")));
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
                return Err(error(format!("{name} expands beyond the size limit.")));
            }
            std::io::Write::write_all(&mut file, &buf[..n])?;
        }
        if seen.insert(rel.clone()) {
            out.push(rel);
        }
    }
    Ok(out)
}

/// Download one package and put its files into root/Shaders and root/Textures; returns how many files. The archive
/// is checked and unpacked to a temp folder first, so a failed download changes nothing.
pub async fn install(root: &Path, package: &Value, cancel: &Cancel) -> Result<usize, Error> {
    let (id, name) = (
        text_of(package, "id").to_owned(),
        py::str_of(&package["name"]),
    );
    let part = root.join(format!(".{id}.part"));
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
        let url = text_of(package, "url").to_owned();
        dk::net::download(&url, &archive, None, &options, None)
            .await
            .map_err(|e| error(format!("{name} could not be downloaded: {e}.")))?;
        let (archive_, files_, package_, name_) = (
            archive.clone(),
            part.join("files"),
            package.clone(),
            name.clone(),
        );
        let (root, part, id) = (root.to_owned(), part.clone(), id.clone());
        tokio::task::spawn_blocking(move || {
            let files = unpack(&archive_, &files_, &package_, &name_)?;
            if !files.iter().any(|f| f.to_lowercase().ends_with(".fx")) {
                return Err(error(format!("{name_} contains no effect files.")));
            }
            let mut index = load_index(&root);
            let new: BTreeSet<&String> = files.iter().collect();
            let stale: BTreeSet<String> = listed(&index, &id)
                .into_iter()
                .filter(|f| !new.contains(f))
                .collect();
            // recorded before the files move in: an interrupted install leaves nothing removing the package would miss
            let mut all: Vec<String> = new
                .iter()
                .map(|f| (*f).clone())
                .chain(stale.iter().cloned())
                .collect();
            all.sort();
            all.dedup();
            index.insert(id.clone(), json!(all));
            save_index(&root, &index)?;
            for rel in &files {
                let dst = under(&root, rel);
                if let Some(parent) = dst.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::rename(under(&part.join("files"), rel), &dst)?;
            }
            let mut sorted = files.clone();
            sorted.sort();
            index.insert(id, json!(sorted));
            drop_files(&root, &stale, &index);
            save_index(&root, &index)?;
            Ok(files.len())
        })
        .await
        .map_err(|e| Error::new("PanicException", e.to_string()))?
    }
    .await;
    let _ = std::fs::remove_dir_all(&part);
    result.map_err(|e| match e.is_os() {
        true => error(format!("{name} could not be saved ({}).", e.shown())),
        false => e,
    })
}

/// Delete files no installed package lists any more.
fn drop_files(root: &Path, files: &BTreeSet<String>, index: &Map<String, Value>) {
    let still: BTreeSet<&str> = index
        .values()
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    for rel in files {
        if still.contains(rel.as_str()) || rel.split('/').any(|p| p == "..") {
            continue;
        }
        let _ = std::fs::remove_file(under(root, rel)); // already gone, or left for the next update to overwrite
    }
}

pub fn remove(root: &Path, id: &Value) -> Result<(), Error> {
    let mut index = load_index(root);
    let Some(id) = id.as_str().filter(|i| index.contains_key(*i)) else {
        return Ok(());
    };
    let files: BTreeSet<String> = listed(&index, id).into_iter().collect();
    index.shift_remove(id);
    drop_files(root, &files, &index);
    save_index(root, &index)
}

#[cfg(test)]
mod tests;
