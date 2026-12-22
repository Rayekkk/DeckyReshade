// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! manifest.json, the list of games set up: the only record of what the plugin put into game folders.
//!
//! A list with anything wrong in it comes back from its last-good copy, which only ever gets a list that is right in
//! every entry. Only without such a copy is the damaged one read field by field: a value that cannot be read costs that
//! field, and is written back as it was. An entry whose folder or lists of files cannot be read is left in the file and
//! its game cannot be changed, nor any other in the same folder: what the plugin put there, and what was the user's
//! before, cannot be told. When the file is no list of games at all (or cannot be read) `problem` says why and nothing
//! is saved over it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use dk::Error;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

/// The answer to a change of a game whose record cannot be read.
pub const UNREADABLE: &str = "The record of what was put into this game's folder is damaged, so the game cannot be \
                              changed. It is kept as it is; the Decky log has the details.";

/// Files by name with their SHA-256.
pub type Files = IndexMap<String, String>;

/// Our DLL override in a game's Wine prefix.
#[derive(Clone, Debug, PartialEq)]
pub struct Wine {
    pub prefix: String,
    pub exe: String,
    pub dll: String,
}

/// The game's Engine.ini with our values in it.
#[derive(Clone, Debug, PartialEq)]
pub struct IniRecord {
    /// "" when the list does not say (the file then stays as it is).
    pub path: String,
    /// Whether the game had one; None when the list does not say.
    pub existed: Option<bool>,
    /// The mode of the game's own.
    pub mode: Option<u32>,
    /// Of the file we wrote.
    pub sha256: String,
}

/// What the user chose for a game besides the program and its API.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choices {
    pub autohdr: bool,
    /// The RenoDX mod's name in the list, "" for none.
    pub renodx: String,
    /// The add-on file that mod had.
    pub renodx_file: Option<String>,
}

/// One game set up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    /// The folder of the program, where our files are (paths.rs says how one that is not UTF-8 is written).
    pub target_dir: String,
    /// The files we put there.
    pub files: Files,
    /// The program in the game's folder.
    pub exe: String,
    pub api: String,
    pub bits: u32,
    /// Files that were there before us with the same bytes: used as they are and never ours.
    pub theirs: Vec<String>,
    pub wine: Option<Wine>,
    /// Files set aside while ours are in their place, with the SHA-256 of the file set aside.
    pub backups: Files,
    /// Of the files being replaced right now: what they were before.
    pub replacing: Files,
    pub engine_ini: Option<IniRecord>,
    /// None: a turn-on or a turn-off was cut off, and `install::finish` takes the game's files out.
    pub enabled_at: Option<String>,
    pub choices: Choices,
    /// Sessions in a row in which ReShade did not load.
    pub missed: Option<u64>,
    /// The user was told that AutoHDR leaves this game in SDR.
    pub autohdr_warned: bool,
    /// The entry as the file has it: saving changes the fields that are different now and leaves the rest.
    saved: Map<String, Value>,
}

/// A whole number, also one written as `64.0`.
fn whole(value: Option<&Value>) -> Option<u64> {
    let number = value?.as_f64()?;
    (number >= 0.0 && number.fract() == 0.0).then_some(number as u64)
}

fn small(value: Option<&Value>) -> Option<u32> {
    u32::try_from(whole(value)?).ok()
}

/// A switch; a number in its place counts as on unless it is 0, anything else is None.
fn switch(value: Option<&Value>) -> Option<bool> {
    match value? {
        Value::Bool(on) => Some(*on),
        Value::Number(number) => Some(number.as_f64() != Some(0.0)),
        _ => None,
    }
}

/// Files with their SHA-256; None when any of it cannot be read.
fn files(value: &Value) -> Option<Files> {
    let sha = |(name, sha): (&String, &Value)| Some((name.clone(), sha.as_str()?.to_owned()));
    value.as_object()?.iter().map(sha).collect()
}

/// The game a key stands for ("070" is 70 too).
fn app_id(key: &str) -> Option<u64> {
    let digits = key.bytes().all(|b| b.is_ascii_digit());
    key.parse().ok().filter(|_| digits)
}

/// Changes in `saved` what is different between `was` and `now`, and nothing else.
fn update(saved: &mut Map<String, Value>, was: &Map<String, Value>, now: Map<String, Value>) {
    for key in was.keys().filter(|key| !now.contains_key(*key)) {
        saved.shift_remove(key);
    }
    for (key, value) in now {
        let before = was.get(&key);
        if before == Some(&value) {
            continue;
        }
        match (value, before, saved.get_mut(&key)) {
            (Value::Object(now), Some(Value::Object(was)), Some(Value::Object(saved))) => {
                update(saved, was, now);
            }
            (value, _, _) => {
                saved.insert(key, value);
            }
        }
    }
}

/// Whether an entry has every field everything here relies on.
fn is_whole(entry: &Value) -> bool {
    let texts = |v: &Value, keys: &[&str]| keys.iter().all(|k| v[*k].is_string());
    let or_none = |key: &str, good: &dyn Fn(&Value) -> bool| entry.get(key).is_none_or(good);
    texts(entry, &["name", "target_dir", "exe", "api"])
        && (entry["bits"].is_i64() || entry["bits"].is_u64())
        && files(&entry["files"]).is_some()
        && or_none("wine", &|w| texts(w, &["prefix", "exe", "dll"]))
        && or_none("backups", &|b| files(b).is_some())
        && or_none("engine_ini", &|i| texts(i, &["path", "sha256"]))
}

/// What a list must be to be trusted as it is, and to become the last-good copy.
fn check(list: &Value) -> Result<(), String> {
    dk::json::require_object(list)?;
    let mut games = HashSet::new();
    for (key, entry) in list.as_object().into_iter().flatten() {
        if !app_id(key).is_some_and(|appid| games.insert(appid)) || !is_whole(entry) {
            return Err(format!("entry {key:?} is not a game set up by this plugin"));
        }
    }
    Ok(())
}

impl Entry {
    /// A game about to be set up: recorded as not on until its files are there.
    pub fn new(name: &str, target_dir: &str) -> Self {
        let saved = json!({"name": name, "target_dir": target_dir, "files": {}});
        Self::read(0, &saved).expect("has a folder")
    }

    /// Records a file about to be written; `replacing` keeps the hash of one replaced until the write is done.
    pub fn will_write(&mut self, name: &str, sha256: &str) {
        let old = self.files.insert(name.to_owned(), sha256.to_owned());
        if let Some(old) = old.filter(|old| old != sha256) {
            self.replacing.insert(name.to_owned(), old);
        }
    }

    /// None when the folder or the files cannot be read: without them nothing may be done with the game.
    fn read(appid: u64, value: &Value) -> Option<Self> {
        let saved = value.as_object()?;
        let text = |key: &str| saved.get(key).and_then(Value::as_str).map(str::to_owned);
        let target_dir = text("target_dir").filter(|folder| !folder.is_empty())?;
        let api = text("api").unwrap_or_default();
        let wine = |wine: &Value| {
            Some(Wine {
                prefix: wine.get("prefix")?.as_str()?.to_owned(),
                exe: wine.get("exe")?.as_str()?.to_owned(),
                dll: wine.get("dll")?.as_str()?.to_owned(),
            })
        };
        let engine_ini = |ini: &Value| {
            let text = |key: &str| ini[key].as_str().unwrap_or_default().to_owned();
            IniRecord {
                path: text("path"),
                existed: switch(ini.get("existed")),
                mode: small(ini.get("mode")),
                sha256: text("sha256"),
            }
        };
        let theirs = saved.get("theirs").and_then(Value::as_array);
        Some(Self {
            name: text("name").unwrap_or_else(|| format!("App {appid}")),
            files: files(saved.get("files")?)?,
            exe: text("exe").unwrap_or_default(),
            bits: small(saved.get("bits")).unwrap_or(0),
            theirs: theirs
                .into_iter()
                .flatten()
                .filter_map(|name| name.as_str().map(str::to_owned))
                .collect(),
            wine: saved.get("wine").and_then(wine),
            backups: match saved.get("backups") {
                None | Some(Value::Null) => Files::new(),
                Some(map) => files(map)?,
            },
            replacing: saved.get("replacing").and_then(files).unwrap_or_default(),
            engine_ini: saved
                .get("engine_ini")
                .filter(|ini| !ini.is_null())
                .map(engine_ini),
            enabled_at: match saved.get("enabled_at") {
                None | Some(Value::Null) => None,
                Some(Value::String(at)) => Some(at.clone()).filter(|at| !at.is_empty()),
                // of another kind: it says that the game is on, unless it is a plain no
                Some(at) => (switch(Some(at)) != Some(false)).then(|| at.to_string()),
            },
            choices: Choices {
                autohdr: switch(saved.get("autohdr")).unwrap_or(false),
                renodx: text("renodx").unwrap_or_default(),
                renodx_file: text("renodx_file").filter(|file| !file.is_empty()),
            },
            missed: whole(saved.get("missed")),
            autohdr_warned: switch(saved.get("autohdr_warned")).unwrap_or(false),
            target_dir,
            api,
            saved: saved.clone(),
        })
    }

    /// The fields as the file has them, in the order every version wrote them; one without a value is left out.
    fn fields(&self) -> Map<String, Value> {
        let wine = |w: &Wine| json!({"prefix": w.prefix, "exe": w.exe, "dll": w.dll});
        let engine_ini = |i: &IniRecord| json!({"path": i.path, "existed": i.existed, "mode": i.mode, "sha256": i.sha256});
        let replacing = Some(&self.replacing).filter(|files| !files.is_empty());
        [
            ("name", Some(json!(self.name))),
            ("target_dir", Some(json!(self.target_dir))),
            ("files", Some(json!(self.files))),
            ("exe", Some(json!(self.exe))),
            ("api", Some(json!(self.api))),
            ("bits", Some(json!(self.bits))),
            ("theirs", Some(json!(self.theirs))),
            ("wine", self.wine.as_ref().map(wine)),
            ("backups", Some(json!(self.backups))),
            ("replacing", replacing.map(|files| json!(files))),
            ("engine_ini", self.engine_ini.as_ref().map(engine_ini)),
            ("enabled_at", self.enabled_at.as_ref().map(|at| json!(at))),
            ("autohdr", Some(json!(self.choices.autohdr))),
            ("renodx", Some(json!(self.choices.renodx))),
            ("renodx_file", Some(json!(self.choices.renodx_file))),
            ("missed", self.missed.map(|n| json!(n))),
            ("autohdr_warned", Some(json!(self.autohdr_warned))),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key.to_owned(), value?)))
        .collect()
    }

    /// The entry as the file gets it. Keys that are new go to the end.
    fn write(&mut self, appid: u64) -> &Map<String, Value> {
        let was = Self::read(appid, &Value::Object(self.saved.clone())).unwrap_or_default();
        let now = self.fields();
        update(&mut self.saved, &was.fields(), now);
        &self.saved
    }

    /// Everything is in place: the game is on from here, with these choices.
    pub fn turned_on(&mut self, choices: &Choices) {
        self.enabled_at = Some(dk::time::now_iso());
        self.choices = choices.clone();
        // all of them are written, also those that say no
        for (key, value) in [
            ("enabled_at", json!(self.enabled_at)),
            ("autohdr", json!(choices.autohdr)),
            ("renodx", json!(choices.renodx)),
            ("renodx_file", json!(choices.renodx_file)),
        ] {
            self.saved.insert(key.to_owned(), value);
        }
    }

    /// Whether a file with this SHA-256 is one we wrote: the last one, or the one before when a write was cut off.
    pub fn wrote(&self, name: &str, sha256: &str) -> bool {
        let recorded = |files: &Files| files.get(name).is_some_and(|sha| sha == sha256);
        !sha256.is_empty() && (recorded(&self.files) || recorded(&self.replacing))
    }
}

/// A damaged list without a last-good copy, when it still is one: some entry of it is a game's.
fn in_parts(path: &Path) -> Option<Value> {
    let list = dk::json::parse(&std::fs::read(path).ok()?, None).ok()?;
    let is_game = |(key, entry): (&String, &Value)| app_id(key).is_some() && entry.is_object();
    list.as_object()?.iter().any(is_game).then_some(list)
}

#[derive(Clone)]
pub struct Manifest {
    path: PathBuf,
    /// The games set up by app id, in the file's order.
    pub entries: IndexMap<u64, Entry>,
    /// What cannot be read, and every record of a game that has two: kept in the file as it is.
    pub unread: Map<String, Value>,
    pub problem: String,
    pub recovered: String,
}

impl Manifest {
    pub fn open(path: PathBuf) -> Self {
        let mut manifest = Self {
            path,
            entries: IndexMap::new(),
            unread: Map::new(),
            problem: String::new(),
            recovered: String::new(),
        };
        let options = dk::fs::Json {
            validate: Some(&check),
            ..Default::default()
        };
        let mut loaded = match dk::fs::load_json(&manifest.path, json!({}), &options) {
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
        let parts = (loaded.status == Status::Lost)
            .then(|| in_parts(&manifest.path))
            .flatten();
        if let Some(parts) = parts {
            loaded.value = parts;
        } else if loaded.status == Status::Lost {
            manifest.problem =
                "The list of games set up is damaged, so no game can be changed. It is kept as it \
                                is; the Decky log has the details."
                    .into();
        }
        if matches!(loaded.status, Status::Lost | Status::Recovered) {
            manifest.recovered = loaded.detail;
        }
        if let Value::Object(map) = loaded.value {
            manifest.read(map);
        }
        manifest
    }

    fn read(&mut self, map: Map<String, Value>) {
        let games: Vec<u64> = map.keys().filter_map(|key| app_id(key)).collect();
        for (key, value) in map {
            let once = |appid: &u64| games.iter().filter(|game| *game == appid).count() == 1;
            let appid = app_id(&key).filter(once);
            match appid.and_then(|id| Some((id, Entry::read(id, &value)?))) {
                Some((appid, entry)) => {
                    if !is_whole(&value) {
                        warn!("manifest.json: game {appid} is damaged; what can be read is used");
                    }
                    self.entries.insert(appid, entry);
                }
                None => {
                    warn!("manifest.json: entry {key:?} cannot be read and is kept as it is");
                    self.unread.insert(key, value);
                }
            }
        }
    }

    /// Refuses a change of a game, or of files in a folder, that an unreadable record speaks of.
    pub fn may_change(&self, appid: u64, folder: &str) -> Result<(), Error> {
        let about = |(key, entry): (&String, &Value)| {
            app_id(key) == Some(appid) || entry["target_dir"].as_str() == Some(folder)
        };
        match self.unread.iter().any(about) {
            true => Err(Error::refusal(UNREADABLE)),
            false => Ok(()),
        }
    }

    /// The list as the file has it now: a change that stopped halfway saved there what it did.
    pub fn read_again(&self) -> Self {
        Self::open(self.path.clone())
    }

    pub fn save(&mut self) -> Result<(), Error> {
        #[cfg(test)]
        crate::tests::on_save();
        if !self.problem.is_empty() {
            return Err(Error::refusal(self.problem.clone()));
        }
        let entries = self.entries.iter_mut();
        let mut list: Map<String, Value> = entries
            .map(|(appid, entry)| {
                (
                    appid.to_string(),
                    Value::Object(entry.write(*appid).clone()),
                )
            })
            .collect();
        list.extend(self.unread.clone());
        let list = Value::Object(list);
        if check(&list).is_ok() {
            dk::fs::write_json(&self.path, &list, &Default::default())?;
            return Ok(());
        }
        // still damaged: without the last-good copy, which would then no longer be one
        let format = dk::fs::Format::default();
        let text = format!("{}\n", dk::json::dumps(&list, Some(format.indent)));
        let options = dk::fs::WriteOptions {
            mode: Some(format.mode),
            folder_mode: format.folder_mode,
            ..Default::default()
        };
        dk::fs::write_atomic(
            &self.path,
            dk::fs::Content::Bytes(text.as_bytes()),
            &options,
        )?;
        Ok(())
    }

    /// The entry of a game as it is now, in the list and in the file.
    pub fn record(&mut self, appid: u64, entry: &mut Entry) -> Result<(), Error> {
        entry.write(appid);
        self.entries.insert(appid, entry.clone());
        self.save()
    }
}

#[cfg(test)]
mod tests;
