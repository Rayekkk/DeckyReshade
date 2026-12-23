// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! What the plugin keeps between starts besides the list of games: the settings, the ReShade build in use and
//! RenoDX's list. Read field by field: one that cannot be read has its default and costs no other.

use std::path::Path;

use dk::Error;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::release;
use crate::renodx::{self, Mod};

/// 2: engine-wide mods, 3: notes without the engine, 4: Engine.ini and settings; older: fetched again
pub const RENODX_FORMAT: u64 = 4;

/// One of the plugin's own JSON files, {} when it is missing or cannot be read (dk::fs recovers a damaged one).
fn read(path: &Path) -> Map<String, Value> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let options = dk::fs::Json {
        validate: Some(&dk::json::require_object),
        ..Default::default()
    };
    match dk::fs::load_json(path, json!({}), &options) {
        Ok(loaded) => {
            use dk::fs::Status;
            if matches!(loaded.status, Status::Recovered | Status::Lost) {
                warn!("{name} {}: {}", loaded.status.as_str(), loaded.detail);
            }
            loaded.value.as_object().cloned().unwrap_or_default()
        }
        Err(e) => {
            error!("{name} could not be read: {}", e.shown());
            Map::new()
        }
    }
}

fn text(saved: &Map<String, Value>, key: &str) -> Option<String> {
    saved.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn write(path: &Path, saved: &impl Serialize) -> Result<(), Error> {
    dk::fs::write_json(path, &json!(saved), &Default::default())?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// ReShade's add-on build
    pub addon: bool,
    /// whether the file said so, not the default
    pub addon_read: bool,
    /// "latest" or one of the known versions
    pub version: String,
    /// The user puts ReShade's line into each game's launch options and the plugin leaves Wine alone.
    pub use_launch_options: bool,
    /// The file's other keys, kept for the version that knows them.
    other: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            addon: true,
            addon_read: false,
            version: "latest".into(),
            use_launch_options: false,
            other: Map::new(),
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        let mut saved = read(path);
        let default = Self::default();
        let mut take = |key: &str| saved.shift_remove(key).unwrap_or_default();
        let (addon, version) = (take("addon"), take("version"));
        let use_launch_options = take("use_launch_options");
        let known = |version: &&str| release::versions().contains(version);
        Self {
            addon: addon.as_bool().unwrap_or(default.addon),
            addon_read: addon.is_boolean(),
            version: match version.as_str().filter(known) {
                Some(version) => version.to_owned(),
                None => default.version,
            },
            use_launch_options: use_launch_options
                .as_bool()
                .unwrap_or(default.use_launch_options),
            other: saved,
        }
    }

    /// What the panel gets.
    pub fn view(&self) -> Value {
        json!({"addon": self.addon, "version": self.version, "use_launch_options": self.use_launch_options})
    }

    pub fn save(&self, path: &Path) -> Result<(), Error> {
        let mut all = self.view();
        if let Value::Object(all) = &mut all {
            all.extend(self.other.clone());
        }
        write(path, &all)
    }
}

/// The ReShade build games use, and what reshade.me said last.
#[derive(Clone, Debug, Default)]
pub struct Release {
    pub version: Option<String>,
    pub addon: Option<bool>,
    pub latest: Option<String>,
    pub checked_at: Option<f64>,
    pub check_error: Option<String>,
    /// The file as it was read or written last, with what is not known here.
    saved: Map<String, Value>,
}

impl Release {
    pub fn load(path: &Path) -> Self {
        let saved = read(path);
        Self {
            version: text(&saved, "version"),
            addon: saved.get("addon").and_then(Value::as_bool),
            latest: text(&saved, "latest"),
            checked_at: saved.get("checked_at").and_then(Value::as_f64),
            check_error: text(&saved, "check_error"),
            saved,
        }
    }

    pub fn save(&mut self, path: &Path) -> Result<(), Error> {
        // a time that is still the same stays as it is written
        let was = self.saved.get("checked_at").and_then(Value::as_f64);
        let checked_at = self.checked_at.filter(|at| was != Some(*at));
        let fields = [
            ("latest", self.latest.as_ref().map(|v| json!(v))),
            ("check_error", self.check_error.as_ref().map(|v| json!(v))),
            ("checked_at", checked_at.map(|v| json!(v))),
            ("version", self.version.as_ref().map(|v| json!(v))),
            ("addon", self.addon.map(|v| json!(v))),
        ];
        for (key, value) in fields {
            if let Some(value) = value {
                self.saved.insert(key.to_owned(), value);
            }
        }
        write(path, &self.saved)
    }
}

/// The RenoDX wiki's mod list.
#[derive(Clone, Debug, Default, Serialize)]
pub struct RenodxList {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mods: Vec<Mod>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<f64>,
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<u64>,
}

impl RenodxList {
    pub fn load(path: &Path) -> Self {
        let saved = read(path);
        Self {
            mods: saved.get("mods").map(renodx::saved).unwrap_or_default(),
            fetched_at: saved.get("fetched_at").and_then(Value::as_f64),
            error: text(&saved, "error").unwrap_or_default(),
            format: saved.get("format").and_then(Value::as_u64),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), Error> {
        write(path, self)
    }

    /// The mod of that name.
    pub fn find(&self, name: &str) -> Option<&Mod> {
        self.mods.iter().find(|m| m.name == name)
    }
}

#[cfg(test)]
mod tests;
