// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! manifest.json, the list of games set up: the only record of what the plugin put into game folders.
//!
//! A list with anything wrong in it comes back from its last-good copy. When that is impossible (or the file cannot be
//! read) `problem` says why, no game is changed and nothing is saved over it: which files are ours depends on the whole
//! entry, so a damaged one is never read in parts.

use std::path::PathBuf;

use dk::Error;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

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

/// The games of a list, in its order. Every entry must be right; of two keys for one game ("070" and "70") the last
/// counts.
fn games(list: &Value) -> Result<IndexMap<u64, Entry>, String> {
    dk::json::require_object(list)?;
    let mut games = IndexMap::new();
    for (key, value) in list.as_object().into_iter().flatten() {
        let Some((appid, entry)) = app_id(key).zip(Entry::read(value)) else {
            return Err(format!("entry {key:?} is not a game set up by this plugin"));
        };
        games.insert(appid, entry);
    }
    Ok(games)
}

impl Wine {
    fn read(value: &Value) -> Option<Self> {
        let text = |key: &str| Some(value.get(key)?.as_str()?.to_owned());
        Some(Self {
            prefix: text("prefix")?,
            exe: text("exe")?,
            dll: text("dll")?,
        })
    }
}

impl IniRecord {
    fn read(value: &Value) -> Option<Self> {
        let text = |key: &str| Some(value.get(key)?.as_str()?.to_owned());
        Some(Self {
            path: text("path")?,
            existed: switch(value.get("existed")),
            mode: small(value.get("mode")),
            sha256: text("sha256")?,
        })
    }
}

impl Entry {
    /// A game about to be set up: recorded as not on until its files are there.
    pub fn new(name: &str, target_dir: &str) -> Self {
        let saved = Map::from_iter([
            ("name".to_owned(), json!(name)),
            ("target_dir".to_owned(), json!(target_dir)),
            ("files".to_owned(), json!({})),
        ]);
        Self {
            name: name.to_owned(),
            target_dir: target_dir.to_owned(),
            saved,
            ..Self::default()
        }
    }

    /// Records a file about to be written; `replacing` keeps the hash of the one it replaces (`found`, ours) until the
    /// write is done. That is the one on the disk: the last one recorded may never have been written.
    pub fn will_write(&mut self, name: &str, sha256: &str, found: Option<&str>) {
        self.files.insert(name.to_owned(), sha256.to_owned());
        if let Some(found) = found.filter(|found| *found != sha256) {
            self.replacing.insert(name.to_owned(), found.to_owned());
        }
    }

    /// None when a field that says what was put where is missing or of a wrong kind; another one then has its default.
    fn read(value: &Value) -> Option<Self> {
        let saved = value.as_object()?;
        let text = |key: &str| saved.get(key).and_then(Value::as_str).map(str::to_owned);
        let bits = saved.get("bits").filter(|b| b.is_i64() || b.is_u64())?;
        let theirs = saved.get("theirs").and_then(Value::as_array);
        Some(Self {
            name: text("name")?,
            target_dir: text("target_dir")?,
            files: files(saved.get("files")?)?,
            exe: text("exe")?,
            api: text("api")?,
            bits: small(Some(bits)).unwrap_or(0),
            theirs: theirs
                .into_iter()
                .flatten()
                .filter_map(|name| name.as_str().map(str::to_owned))
                .collect(),
            wine: match saved.get("wine") {
                Some(wine) => Some(Wine::read(wine)?),
                None => None,
            },
            backups: match saved.get("backups") {
                Some(map) => files(map)?,
                None => Files::new(),
            },
            replacing: saved.get("replacing").and_then(files).unwrap_or_default(),
            engine_ini: match saved.get("engine_ini") {
                Some(ini) => Some(IniRecord::read(ini)?),
                None => None,
            },
            enabled_at: text("enabled_at").filter(|at| !at.is_empty()),
            choices: Choices {
                autohdr: switch(saved.get("autohdr")).unwrap_or(false),
                renodx: text("renodx").unwrap_or_default(),
                renodx_file: text("renodx_file").filter(|file| !file.is_empty()),
            },
            missed: whole(saved.get("missed")),
            autohdr_warned: switch(saved.get("autohdr_warned")).unwrap_or(false),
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
    fn write(&mut self) -> &Map<String, Value> {
        let was = Self::read(&Value::Object(self.saved.clone())).unwrap_or_default();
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

    /// Takes over what another entry of the same folder has on record there.
    pub fn take_over(&mut self, other: &Self) {
        self.theirs.retain(|name| !other.files.contains_key(name));
        for (name, sha256) in &other.files {
            match self.files.get(name) {
                None => {
                    self.files.insert(name.clone(), sha256.clone());
                }
                // the folder has one of the two
                Some(own) if own != sha256 => {
                    let replacing = self.replacing.entry(name.clone());
                    replacing.or_insert_with(|| sha256.clone());
                }
                Some(_) => {}
            }
        }
        for (own, others) in [
            (&mut self.replacing, &other.replacing),
            (&mut self.backups, &other.backups),
        ] {
            for (name, sha256) in others {
                let own = own.entry(name.clone());
                own.or_insert_with(|| sha256.clone());
            }
        }
    }

    /// Whether a file with this SHA-256 is one we wrote: the last one, or the one before when a write was cut off.
    pub fn wrote(&self, name: &str, sha256: &str) -> bool {
        let recorded = |files: &Files| files.get(name).is_some_and(|sha| sha == sha256);
        !sha256.is_empty() && (recorded(&self.files) || recorded(&self.replacing))
    }
}

#[derive(Clone)]
pub struct Manifest {
    path: PathBuf,
    /// The games set up by app id, in the file's order.
    pub entries: IndexMap<u64, Entry>,
    pub problem: String,
    pub recovered: String,
}

impl Manifest {
    pub fn open(path: PathBuf) -> Self {
        let mut manifest = Self {
            path,
            entries: IndexMap::new(),
            problem: String::new(),
            recovered: String::new(),
        };
        let check = |list: &Value| games(list).map(|_| ());
        let options = dk::fs::Json {
            validate: Some(&check),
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
        if matches!(loaded.status, Status::Lost | Status::Recovered) {
            manifest.recovered = loaded.detail;
        }
        match games(&loaded.value) {
            Ok(games) if loaded.status != Status::Lost => manifest.entries = games,
            _ => {
                manifest.problem =
                    "The list of games set up is damaged, so no game can be changed. It is kept as it \
                                    is; the Decky log has the details."
                        .into();
            }
        }
        manifest
    }

    pub fn save(&mut self) -> Result<(), Error> {
        #[cfg(test)]
        crate::tests::on_save();
        if !self.problem.is_empty() {
            return Err(Error::refusal(self.problem.clone()));
        }
        let entries = self.entries.iter_mut();
        let list: Map<String, Value> = entries
            .map(|(appid, entry)| (appid.to_string(), Value::Object(entry.write().clone())))
            .collect();
        dk::fs::write_json(&self.path, &Value::Object(list), &Default::default())?;
        Ok(())
    }

    /// The entry of a game as it is now, in the list and in the file.
    pub fn record(&mut self, appid: u64, entry: &mut Entry) -> Result<(), Error> {
        entry.write();
        self.entries.insert(appid, entry.clone());
        self.save()
    }
}

#[cfg(test)]
mod tests;
