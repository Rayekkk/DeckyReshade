// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! DeckyReshade - ReShade for Steam and non-Steam games under Proton, set up from Gaming Mode.
//!
//! ReShade (release.rs) and shader packages (shaders.rs) are downloaded once into the plugin's data folder; each game
//! gets the ReShade DLL for its executable and API plus a ReShade.ini pointing at the shared shaders (install.rs).
//! Launch options are not needed: Proton loads ReShade from the game folder by itself, and the APIs it does not cover
//! get a Wine setting in the game's prefix. Long downloads run one at a time as a "job" the panel polls.
//!
//! Every RPC answers {"ok", "error"?, "state"?, ...} (DeckyKit D2, dk::rpc). A failed job also stays in
//! state.job.error, which the panel shows until the user dismisses it. Every answer and file is the one
//! DeckyReshade 1.x (Python) gave, so the games set up and the settings carry over.

// dk::plugin's log macros, but the home folder is logged as ~ (diag::log); use no others
macro_rules! info { ($($t:tt)*) => { $crate::diag::log(dk::plugin::Level::Info, &format!($($t)*)) } }
macro_rules! warn { ($($t:tt)*) => { $crate::diag::log(dk::plugin::Level::Warning, &format!($($t)*)) } }
macro_rules! error { ($($t:tt)*) => { $crate::diag::log(dk::plugin::Level::Error, &format!($($t)*)) } }

mod diag;
mod games;
mod install;
mod release;
mod renodx;
mod shaders;
mod values;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use dk::net::Cancel;
use dk::plugin::Plugin;
use dk::rpc::{Boundary, Methods, Ready, fail, ok, with};
use dk::update::{Config, Updates};
use dk::{Error, json};
use serde_json::{Map, Value};

use games::Game;
use install::Manifest;

const REPOSITORY: &str = "Rayekkk/DeckyReshade";
const CHECK_EVERY: f64 = 24.0 * 3600.0;
/// 2: engine-wide mods, 3: notes without the engine, 4: Engine.ini and settings; older: fetched again
const RENODX_FORMAT: i64 = 4;
/// the effect that turns SDR into HDR, from ReShade's package list
const AUTOHDR_PACKAGE: &str = "advancedautohdr-by-pumbo";
/// Failures whose text is written for the user; anything else is shown by its type only (its text may hold a path).
const EXPECTED: [&str; 4] = ["InstallError", "ReleaseError", "RenoDXError", "ShaderError"];
const NOT_FOUND: &str = "Game not found; close and reopen this menu to rescan the library.";

/// addon: ReShade's add-on build; version: "latest" or one of the known versions; use_launch_options: the user puts
/// ReShade's line into each game's launch options and the plugin leaves Wine alone.
fn default_settings() -> Map<String, Value> {
    object(json!({"addon": true, "version": "latest", "use_launch_options": false}))
}

fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn message(e: &Error) -> String {
    match EXPECTED.contains(&e.name()) {
        true => e.message().to_owned(),
        false => format!(
            "Unexpected error ({}). Details are in the Decky log.",
            e.name()
        ),
    }
}

/// A refusal (an expected error of our own) as a warning; anything else as an error.
fn log_failure(what: &str, e: &Error) {
    match EXPECTED.contains(&e.name()) {
        true => warn!("{what}: {}", e.message()),
        false => error!("{what}: {e}"),
    }
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// Seconds east of UTC, from `date +%z` (as drl-plugin's log stamps).
/// shortcut: no time zone database, so a change of summer time during a run is not seen; enough for a report's name
fn utc_offset() -> i64 {
    let out = std::process::Command::new("date").arg("+%z").output();
    let zone = out
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    let digits: String = zone.chars().filter(char::is_ascii_digit).collect();
    let part = |r: std::ops::Range<usize>| {
        digits
            .get(r)
            .and_then(|p| p.parse::<i64>().ok())
            .unwrap_or(0)
    };
    let sign = if zone.starts_with('-') { -1 } else { 1 };
    sign * (part(0..2) * 3600 + part(2..4) * 60)
}

/// The local time: (YYYYmmdd-HHMMSS, YYYY-mm-dd HH:MM:SS).
fn local_stamps() -> (String, String) {
    let secs = dk::time::now_secs() + utc_offset();
    let (y, m, d) = dk::time::civil(secs.div_euclid(86400));
    let rest = secs.rem_euclid(86400);
    let (h, mi, s) = (rest / 3600, rest / 60 % 60, rest % 60);
    (
        format!("{y:04}{m:02}{d:02}-{h:02}{mi:02}{s:02}"),
        format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02}:{s:02}"),
    )
}

/// Where the plugin reads and writes; a test points them elsewhere.
struct Paths {
    home: PathBuf,
    plugin_dir: PathBuf,
    settings_dir: PathBuf,
    data_dir: PathBuf,
}

impl Paths {
    fn steam_root(&self) -> PathBuf {
        self.home.join(".local").join("share").join("Steam")
    }
}

/// The plugin's version from its plugin.json; "0.0.0" when it cannot be read (as Python).
fn plugin_version(plugin_dir: &Path) -> String {
    std::fs::read(plugin_dir.join("plugin.json"))
        .ok()
        .and_then(|d| serde_json::from_slice::<Value>(&d).ok())
        .and_then(|v| v.get("version").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_else(|| "0.0.0".into())
}

/// One of the plugin's own JSON files, {} when it is missing or cannot be read (dk::fs recovers a damaged one).
fn read_json(path: &Path) -> Map<String, Value> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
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
            object(loaded.value)
        }
        Err(e) => {
            error!("{name} could not be read: {}", e.shown());
            Map::new()
        }
    }
}

/// Whether version a is newer than version b (False when either is missing).
fn newer(a: &Value, b: &Value) -> Result<bool, Error> {
    Ok(values::truthy(a)
        && values::truthy(b)
        && release::version_tuple(a)? > release::version_tuple(b)?)
}

fn load_settings(path: &Path) -> Map<String, Value> {
    let saved = read_json(path);
    let mut settings = default_settings();
    for (k, default) in settings.iter_mut() {
        let same_type = matches!(
            (saved.get(k), &*default),
            (Some(Value::Bool(_)), Value::Bool(_)) | (Some(Value::String(_)), Value::String(_))
        );
        if same_type {
            *default = saved[k].clone();
        }
    }
    let version = settings["version"].as_str().unwrap_or("latest");
    if version != "latest" && !release::versions().contains(&version) {
        settings.insert("version".into(), json!("latest"));
    }
    settings
}

/// A long download as the one job the panel follows (`_job`'s work).
enum Work {
    SwitchBuild(String, bool),
    ApplyVersion,
    Setup(bool),
    Update,
    LoadPackages,
    InstallPackage(Value),
    RemovePackage(Value),
    UpdateShaders,
    RemoveData,
}

/// The plugin's state between calls (`self` in Python).
struct Reshade {
    paths: Paths,
    version: String,
    updates: Updates,
    manifest: RefCell<Manifest>,
    settings: RefCell<Map<String, Value>>,
    /// {"version", "addon"}: the ReShade build games use; {"latest", "checked_at", "check_error"}: reshade.me
    release: RefCell<Map<String, Value>>,
    /// the RenoDX wiki's mod list, kept between restarts: {"mods", "fetched_at", "error", "format"}
    renodx: RefCell<Map<String, Value>>,
    /// appid -> its mod, for the library
    renodx_match: RefCell<HashMap<u64, Value>>,
    games: RefCell<Vec<Game>>,
    scanned: Cell<bool>,
    /// appid -> session start (epoch s)
    sessions: RefCell<HashMap<String, f64>>,
    job: RefCell<(String, String)>,
    /// what a job that worked still has to say; shown like its error
    note: RefCell<String>,
    /// the shader package list, loaded when needed
    packages: RefCell<Option<Vec<Value>>>,
    lock: tokio::sync::Mutex<()>,
    /// settings change during jobs too, so not under lock
    settings_lock: tokio::sync::Mutex<()>,
    /// set by unload: downloads in flight stop, no job starts
    stopping: Cell<bool>,
    cancel: Cancel,
    tasks: RefCell<Vec<tokio::task::JoinHandle<()>>>,
}

impl Reshade {
    fn new(paths: Paths) -> Self {
        let version = plugin_version(&paths.plugin_dir);
        let mut config = Config::new(
            REPOSITORY,
            "DeckyReshade",
            "DeckyReshade",
            &version,
            &paths.home,
        );
        config.package_name = Some("deckyreshade".into());
        config.max_expanded = 64 << 20;
        config.max_members = 512;
        Self {
            manifest: RefCell::new(Manifest::open(paths.settings_dir.join("manifest.json"))),
            settings: RefCell::new(default_settings()),
            release: RefCell::default(),
            renodx: RefCell::default(),
            renodx_match: RefCell::default(),
            games: RefCell::default(),
            scanned: Cell::new(false),
            sessions: RefCell::default(),
            job: RefCell::default(),
            note: RefCell::default(),
            packages: RefCell::default(),
            lock: tokio::sync::Mutex::new(()),
            settings_lock: tokio::sync::Mutex::new(()),
            stopping: Cell::new(false),
            cancel: Cancel::new(),
            tasks: RefCell::default(),
            updates: Updates::new(config).log_to(diag::log),
            version,
            paths,
        }
    }

    fn reshade_root(&self) -> PathBuf {
        self.paths.data_dir.join("reshade")
    }

    fn shaders_root(&self) -> PathBuf {
        self.paths.data_dir.join("shaders")
    }

    fn renodx_root(&self) -> PathBuf {
        self.paths.data_dir.join("renodx")
    }

    fn settings_path(&self) -> PathBuf {
        self.paths.settings_dir.join("settings.json")
    }

    fn release_path(&self) -> PathBuf {
        self.paths.settings_dir.join("reshade.json")
    }

    fn renodx_path(&self) -> PathBuf {
        self.paths.data_dir.join("renodx.json")
    }

    fn setting(&self, key: &str) -> Value {
        self.settings
            .borrow()
            .get(key)
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// `_main` up to the background tasks.
    fn start(&self) -> Result<(), Error> {
        for path in [
            self.reshade_root(),
            self.shaders_root(),
            self.renodx_root(),
            self.paths.settings_dir.clone(),
        ] {
            // a full disk must not stop the start: games are still listed and can be turned off
            if let Err(e) = std::fs::create_dir_all(&path) {
                error!("{}: {e}", path.display());
            }
            if let Err(e) = dk::fs::sweep_temp(&path) {
                warn!("leftover temp files: {e}");
            }
        }
        // downloads cut off before they were unpacked or checked
        for root in [self.reshade_root(), self.shaders_root(), self.renodx_root()] {
            for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let folder = entry.file_type().is_ok_and(|t| t.is_dir());
                let _ = match () {
                    () if folder && name.ends_with(".part") => {
                        std::fs::remove_dir_all(entry.path())
                    }
                    () if !folder && name.ends_with(".new") => std::fs::remove_file(entry.path()),
                    () => Ok(()),
                };
            }
        }
        for name in install::finish(&mut self.manifest.borrow_mut()) {
            info!("{name}: turning ReShade on or off was cut off; it is off now");
        }
        *self.settings.borrow_mut() = load_settings(&self.settings_path());
        *self.release.borrow_mut() = read_json(&self.release_path());
        let mut renodx = read_json(&self.renodx_path());
        if let Some(Value::Array(mods)) = renodx.get_mut("mods") {
            // a list saved before the author check: their files only
            for m in mods.iter_mut() {
                if let Value::Object(m) = m {
                    let files: Map<String, Value> = match m.get("files") {
                        Some(Value::Object(files)) => files
                            .iter()
                            .filter(|(_, u)| renodx::trusted(u))
                            .map(|(b, u)| (b.clone(), u.clone()))
                            .collect(),
                        _ => Map::new(),
                    };
                    m.insert("files".into(), Value::Object(files));
                }
            }
        }
        *self.renodx.borrow_mut() = renodx;
        let manifest = self.manifest.borrow();
        if !manifest.recovered.is_empty() {
            warn!("manifest.json: {}", manifest.recovered);
        }
        if !manifest.problem.is_empty() {
            error!("manifest.json: {}", manifest.problem);
            self.job.borrow_mut().1 = manifest.problem.clone();
        }
        let release = self.release.borrow();
        info!(
            "DeckyReshade {} on {}: settings={} reshade={} addon={} games set up={}",
            self.version,
            diag::os_release(Path::new("/etc/os-release")),
            values::str_of(&Value::Object(self.settings.borrow().clone())),
            values::str_of(release.get("version").unwrap_or(&Value::Null)),
            values::str_of(release.get("addon").unwrap_or(&Value::Null)),
            manifest.entries.len()
        );
        Ok(())
    }

    // ---- state ---------------------------------------------------------------------------------------------------

    fn addon_installed(&self) -> bool {
        self.release
            .borrow()
            .get("addon")
            .is_some_and(values::truthy)
    }

    /// The ReShade version games use, when its files are all there.
    fn installed(&self) -> Option<String> {
        let release = self.release.borrow();
        let version = release.get("version").and_then(Value::as_str)?;
        let addon = release.get("addon").is_some_and(values::truthy);
        let folder = self.reshade_root().join(release::variant(version, addon));
        release::is_complete(&folder).then(|| version.to_owned())
    }

    fn autohdr_ready(&self, packages: &[String]) -> bool {
        [32, 64]
            .iter()
            .all(|b| release::autohdr_path(&self.reshade_root(), *b).is_file())
            && packages.iter().any(|p| p == AUTOHDR_PACKAGE)
    }

    /// {name in the game folder: file} for one game, in Python's order.
    fn sources(
        &self,
        api: &str,
        bits: &Value,
        autohdr: bool,
        renodx_file: Option<&str>,
    ) -> Result<Vec<(String, String)>, Error> {
        sources(
            &self.reshade_root(),
            &self.renodx_root(),
            api,
            bits,
            autohdr,
            renodx_file,
            {
                let release = self.release.borrow();
                let version = release
                    .get("version")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                (version, release.get("addon").is_some_and(values::truthy))
            },
        )
    }

    fn match_renodx(&self) {
        let renodx = self.renodx.borrow();
        let mods: &[Value] = renodx
            .get("mods")
            .and_then(Value::as_array)
            .map_or(&[], |m| m.as_slice());
        let tables = renodx::index(mods);
        *self.renodx_match.borrow_mut() = self
            .games
            .borrow()
            .iter()
            .filter_map(|g| {
                renodx::find(&g.name, mods, &tables).map(|i| (g.appid, mods[i].clone()))
            })
            .collect();
    }

    /// The mod of that name in the list (Python's `==`).
    fn find_mod(&self, name: &Value) -> Option<Value> {
        let renodx = self.renodx.borrow();
        renodx
            .get("mods")
            .and_then(Value::as_array)?
            .iter()
            .find(|m| values::eq(m.get("name").unwrap_or(&Value::Null), name))
            .cloned()
    }

    fn state(&self) -> Result<Value, Error> {
        let release = self.release.borrow().clone();
        let latest = release.get("latest").cloned().unwrap_or(Value::Null);
        let installed = self.installed();
        let known = json!(release::fallback());
        let packages = shaders::installed(&self.shaders_root());
        let installed_value = installed.as_ref().map_or(Value::Null, |v| json!(v));
        let renodx = self.renodx.borrow();
        let count = match renodx.get("mods") {
            Some(Value::Array(m)) => m.len(),
            Some(Value::Object(m)) => m.len(),
            Some(Value::String(m)) => m.chars().count(),
            _ => 0,
        };
        let matched = self.renodx_match.borrow();
        let games: Vec<Value> = self
            .games
            .borrow()
            .iter()
            .map(|g| {
                let status = matched.get(&g.appid).and_then(|m| m.get("status")).cloned();
                json!({"appid": g.appid, "name": g.name, "nonsteam": g.nonsteam,
                       "renodx": status.unwrap_or(Value::Null)})
            })
            .collect();
        let manifest = self.manifest.borrow();
        let mut enabled: Vec<(String, Value)> = manifest
            .entries
            .iter()
            .map(|(a, e)| {
                let name = e.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
                let appid: Value = serde_json::from_str(a).unwrap_or(json!(a));
                let field = |k: &str| e.get(k).cloned().unwrap_or(Value::Null);
                let view = json!({"appid": appid, "name": field("name"), "api": field("api"), "exe": field("exe"),
                                  "bits": field("bits"), "autohdr": e.get("autohdr").is_some_and(values::truthy),
                                  "renodx": e.get("renodx").cloned().unwrap_or(json!(""))});
                (name.to_lowercase(), view)
            })
            .collect();
        enabled.sort_by(|a, b| a.0.cmp(&b.0));
        let launch: Map<String, Value> = games::APIS
            .iter()
            .map(|a| ((*a).to_owned(), json!(install::launch_options(a))))
            .collect();
        let (task, error) = self.job.borrow().clone();
        Ok(json!({
            "version": self.version,
            "home": self.paths.home.to_string_lossy(), // the About page shows a saved update as ~/…
            "reshade": {
                "installed": installed_value,
                "addon": release.get("addon").cloned().unwrap_or(json!(false)),
                "latest": latest,
                "known": known,
                "newer_than_known": if newer(&latest, &known)? { latest.clone() } else { Value::Null },
                "update_available": self.setting("version") == "latest" && newer(&known, &installed_value)?,
                "check_error": release.get("check_error").cloned().unwrap_or(json!("")),
                "versions": release::versions(),
                "autohdr_ready": self.autohdr_ready(&packages),
            },
            "job": {"task": task, "error": error},
            "settings": *self.settings.borrow(),
            "launch_options": launch,
            "renodx": {"count": count, "fetched_at": renodx.get("fetched_at").cloned().unwrap_or(json!(0)),
                       "error": renodx.get("error").cloned().unwrap_or(json!(""))},
            "scanned": self.scanned.get(),
            "games": games,
            "enabled": enabled.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
            "shaders": {"installed": packages, "packages": *self.packages.borrow()},
        }))
    }

    /// The settings with changes, written first: memory changes only once the file has them.
    async fn save_settings(&self, changes: Map<String, Value>) -> Result<(), Error> {
        {
            let _lock = self.settings_lock.lock().await; // each write starts from what the one before it saved
            let mut settings = self.settings.borrow().clone();
            for (k, v) in &changes {
                settings.insert(k.clone(), v.clone());
            }
            dk::fs::write_json(
                &self.settings_path(),
                &Value::Object(settings.clone()),
                &Default::default(),
            )?;
            *self.settings.borrow_mut() = settings;
        }
        info!("settings: {}", values::str_of(&Value::Object(changes)));
        Ok(())
    }

    fn save_release(&self) -> Result<(), Error> {
        let release = Value::Object(self.release.borrow().clone());
        dk::fs::write_json(&self.release_path(), &release, &Default::default())?;
        Ok(())
    }

    fn settings_failed(&self, e: &Error) -> Result<Value, Error> {
        error!("settings not saved: {e}");
        Ok(fail(
            format!("The settings could not be saved ({}).", e.shown()),
            Some(self.state()?),
        ))
    }

    async fn set_setting(&self, key: &Value, value: &Value) -> Result<Value, Error> {
        let known = key
            .as_str()
            .filter(|k| matches!(*k, "addon" | "use_launch_options"));
        let (Some(key), Some(value)) = (known, value.as_bool()) else {
            return Ok(fail("Unknown setting.", Some(self.state()?)));
        };
        let before = self.setting(key);
        if let Err(e) = self.save_settings(pairs([(key, json!(value))])).await {
            if !e.is_os() {
                return Err(e);
            }
            return self.settings_failed(&e);
        }
        let addon = self
            .release
            .borrow()
            .get("addon")
            .cloned()
            .unwrap_or(json!(false));
        let job_running = !self.job.borrow().0.is_empty();
        if key == "addon"
            && self.installed().is_some()
            && (!values::eq(&json!(value), &addon) || job_running)
        {
            let version = self.release.borrow()["version"]
                .as_str()
                .unwrap_or("")
                .to_owned();
            let result = self
                .job(
                    "Switching ReShade build…",
                    false,
                    Work::SwitchBuild(version, value),
                )
                .await?;
            return self.undo_if_failed(result, pairs([(key, before)])).await;
        }
        Ok(ok(Some(self.state()?)))
    }

    /// A switch whose download failed (offline, busy) puts the setting back, so the panel shows what games use.
    async fn undo_if_failed(
        &self,
        mut result: Value,
        before: Map<String, Value>,
    ) -> Result<Value, Error> {
        if result["ok"] != json!(true) {
            if let Err(e) = self.save_settings(before).await {
                if !e.is_os() {
                    return Err(e);
                }
                error!("settings not put back: {e}");
            }
            result["state"] = self.state()?;
        }
        Ok(result)
    }

    async fn set_version(&self, version: &Value) -> Result<Value, Error> {
        let offered = version
            .as_str()
            .filter(|v| *v == "latest" || release::versions().contains(v));
        let Some(version) = offered else {
            return Ok(fail(
                "That ReShade version is not offered.",
                Some(self.state()?),
            ));
        };
        let before = self.setting("version");
        if let Err(e) = self
            .save_settings(pairs([("version", json!(version))]))
            .await
        {
            if !e.is_os() {
                return Err(e);
            }
            return self.settings_failed(&e);
        }
        if self.installed().is_none() {
            return Ok(ok(Some(self.state()?)));
        }
        let result = self
            .job("Switching ReShade version…", false, Work::ApplyVersion)
            .await?;
        self.undo_if_failed(result, pairs([("version", before)]))
            .await
    }

    async fn scan_games(&self) -> Result<Value, Error> {
        let root = self.paths.steam_root();
        let found = tokio::task::spawn_blocking(move || games::all_games(&root))
            .await
            .map_err(|e| Error::new("PanicException", e.to_string()))?;
        *self.games.borrow_mut() = found;
        self.match_renodx();
        self.scanned.set(true);
        if self.manifest.borrow().problem.is_empty() {
            // a game moved to another library or uninstalled since it was set up
            let _lock = self.lock.lock().await;
            let (games, root) = (self.games.borrow().clone(), self.paths.steam_root());
            let changed = self
                .change(move |m| install::follow_moved(m, &games, &root))
                .await
                .unwrap_or_else(|e| {
                    vec![format!("games set up not checked against the library: {e}")]
                });
            for change in changed {
                info!("library: {change}");
            }
        }
        let games = self.games.borrow();
        info!(
            "library: {} game(s), {} of them non-Steam, {} with a RenoDX mod",
            games.len(),
            games.iter().filter(|g| g.nonsteam).count(),
            self.renodx_match.borrow().len()
        );
        drop(games);
        Ok(ok(Some(self.state()?)))
    }

    /// Load the RenoDX wiki's mod list again (also at startup, at most once a day). A failure keeps the old list,
    /// with the reason in state.renodx.error.
    async fn refresh_renodx(&self) -> Result<Value, Error> {
        match renodx::fetch_list(&self.cancel).await {
            Ok(mods) => {
                let installable = mods
                    .iter()
                    .filter(|m| m.get("files").is_some_and(values::truthy))
                    .count();
                info!(
                    "RenoDX list: {} mods, {installable} installable",
                    mods.len()
                );
                *self.renodx.borrow_mut() = object(
                    json!({"mods": mods, "fetched_at": now(), "error": "", "format": RENODX_FORMAT}),
                );
            }
            Err(e) if e.name() == "RenoDXError" => {
                warn!("RenoDX list: {}", e.message());
                self.renodx
                    .borrow_mut()
                    .insert("error".into(), json!(e.message()));
            }
            Err(e) => return Err(e),
        }
        let saved = Value::Object(self.renodx.borrow().clone());
        if let Err(e) = dk::fs::write_json(&self.renodx_path(), &saved, &Default::default()) {
            if !e.is_os() {
                return Err(e);
            }
            error!("RenoDX list not saved: {e}");
        }
        self.match_renodx();
        info!(
            "RenoDX: {} game(s) in the library have a mod",
            self.renodx_match.borrow().len()
        );
        Ok(ok(Some(self.state()?)))
    }

    /// Every mod that can be installed from here, for picking one by hand.
    fn get_renodx_mods(&self) -> Value {
        let renodx = self.renodx.borrow();
        let mut mods: Vec<(String, Value)> = renodx
            .get("mods")
            .and_then(Value::as_array)
            .map_or(&[][..], |m| m.as_slice())
            .iter()
            .filter(|m| m.get("files").is_some_and(values::truthy))
            .map(|m| {
                let name = m.get("name").cloned().unwrap_or(Value::Null);
                let key = name.as_str().unwrap_or("").to_lowercase();
                (key, json!({"name": name, "status": m.get("status").cloned().unwrap_or(Value::Null)}))
            })
            .collect();
        mods.sort_by(|a, b| a.0.cmp(&b.0));
        let list: Vec<Value> = mods.into_iter().map(|(_, m)| m).collect();
        with(ok(None), &pairs([("mods", json!(list))]))
    }

    // ---- jobs: one download at a time, errors kept for the panel ---------------------------------------------

    /// Run work as the one job the panel follows (state.job). A failure is answered and also kept in state.job.error
    /// (not when quiet: the startup auto-update).
    async fn job(&self, label: &str, quiet: bool, work: Work) -> Result<Value, Error> {
        if self.stopping.get() {
            return Ok(fail("DeckyReshade is stopping.", Some(self.state()?)));
        }
        let running = self.job.borrow().0.clone();
        if !running.is_empty() {
            return Ok(fail(
                format!("Wait for “{running}” to finish."),
                Some(self.state()?),
            ));
        }
        *self.job.borrow_mut() = (label.to_owned(), String::new());
        self.note.take();
        info!("job started: {label}");
        let result = {
            let _lock = self.lock.lock().await;
            self.run(work).await
        };
        match result {
            Ok(()) => {
                *self.job.borrow_mut() = (String::new(), self.note.take());
                info!("job done: {label}");
                Ok(ok(Some(self.state()?)))
            }
            // any failure must end the job, or the panel would wait for it forever
            Err(e) => {
                log_failure(&format!("job failed: {label}"), &e);
                let kept = if quiet { String::new() } else { message(&e) };
                *self.job.borrow_mut() = (String::new(), kept);
                Ok(fail(message(&e), Some(self.state()?)))
            }
        }
    }

    async fn run(&self, work: Work) -> Result<(), Error> {
        match work {
            Work::SwitchBuild(version, addon) => self.switch_build(&version, addon).await,
            Work::ApplyVersion => self.apply_version().await,
            Work::Setup(autohdr) => {
                self.apply_version().await?;
                if shaders::installed(&self.shaders_root()).is_empty() {
                    for package in self.ensure_packages().await? {
                        if values::truthy(&package["default"])
                            || values::truthy(&package["required"])
                        {
                            shaders::install(&self.shaders_root(), &package, &self.cancel).await?;
                        }
                    }
                }
                if autohdr {
                    self.ensure_autohdr().await?;
                }
                Ok(())
            }
            Work::Update => self.update().await,
            Work::LoadPackages => self.ensure_packages().await.map(|_| ()),
            Work::InstallPackage(package) => {
                shaders::install(&self.shaders_root(), &package, &self.cancel).await
            }
            Work::RemovePackage(id) => {
                let root = self.shaders_root();
                dk::blocking(move || shaders::remove(&root, &id)).await
            }
            Work::UpdateShaders => {
                for package in self.ensure_packages().await? {
                    let id = package["id"].as_str().unwrap_or("").to_owned();
                    if shaders::installed(&self.shaders_root()).contains(&id) {
                        shaders::install(&self.shaders_root(), &package, &self.cancel).await?;
                    }
                }
                Ok(())
            }
            Work::RemoveData => self.remove_data_now().await,
        }
    }

    /// Fetch one ReShade build, move every game to it, keep only it on disk.
    async fn switch_build(&self, version: &str, addon: bool) -> Result<(), Error> {
        let root = self.reshade_root();
        release::fetch(&root, version, addon, &self.cancel).await?;
        release::fetch_compilers(&root, &self.cancel).await?;
        let (renodx_root, owned) = (self.renodx_root(), version.to_owned());
        let done = self
            .change(move |m| {
                Ok(install::refresh(m, |e| {
                    let api = e.get("api").and_then(Value::as_str).unwrap_or("");
                    let bits = e.get("bits").cloned().unwrap_or(Value::Null);
                    let file = e
                        .get("renodx_file")
                        .filter(|f| values::truthy(f))
                        .and_then(Value::as_str);
                    sources(
                        &root,
                        &renodx_root,
                        api,
                        &bits,
                        e.get("autohdr").is_some_and(values::truthy),
                        file,
                        (owned.clone(), addon),
                    )
                }))
            })
            .await?;
        {
            let mut release = self.release.borrow_mut();
            release.insert("version".into(), json!(version));
            release.insert("addon".into(), json!(addon));
        }
        self.save_release()?;
        let kept = release::variant(version, addon);
        release::prune(&self.reshade_root(), &kept);
        info!("ReShade {kept} in use, {} game(s) updated", done.updated);
        let note = switch_note(version, &done);
        if !note.is_empty() {
            *self.note.borrow_mut() = note;
        }
        Ok(())
    }

    /// Ask reshade.me for its version; None when it cannot be told (remembered for the panel).
    async fn check(&self) -> Result<Option<String>, Error> {
        match release::latest_version(&self.cancel).await {
            Err(e) if e.name() == "ReleaseError" => {
                warn!("version check: {}", e.message());
                {
                    let mut release = self.release.borrow_mut();
                    release.insert("check_error".into(), json!(e.message()));
                    release.insert("checked_at".into(), json!(now()));
                }
                self.save_release()?;
                Ok(None)
            }
            Err(e) => Err(e),
            Ok(latest) => {
                info!("version check: reshade.me offers {latest}");
                {
                    let mut release = self.release.borrow_mut();
                    release.insert("latest".into(), json!(latest));
                    release.insert("check_error".into(), json!(""));
                    release.insert("checked_at".into(), json!(now()));
                }
                self.save_release()?;
                Ok(Some(latest))
            }
        }
    }

    async fn target_version(&self) -> Result<String, Error> {
        let version = self.setting("version");
        if version != "latest" {
            return Ok(version.as_str().unwrap_or("").to_owned());
        }
        self.check().await?; // only tells the panel about a newer release; installed is always a version with known sums
        Ok(release::fallback().to_owned())
    }

    async fn apply_version(&self) -> Result<(), Error> {
        let version = self.target_version().await?;
        let addon = values::truthy(&self.setting("addon"));
        self.switch_build(&version, addon).await
    }

    async fn ensure_packages(&self) -> Result<Vec<Value>, Error> {
        if let Some(packages) = self.packages.borrow().clone() {
            return Ok(packages);
        }
        let packages = shaders::fetch_list(&self.cancel).await?;
        *self.packages.borrow_mut() = Some(packages.clone());
        Ok(packages)
    }

    /// The AutoHDR add-on and the AdvancedAutoHDR effect, downloaded the first time a game uses them.
    async fn ensure_autohdr(&self) -> Result<(), Error> {
        release::fetch_autohdr(&self.reshade_root(), &self.cancel).await?;
        if !shaders::installed(&self.shaders_root())
            .iter()
            .any(|p| p == AUTOHDR_PACKAGE)
        {
            let packages = self.ensure_packages().await?;
            let Some(package) = packages.iter().find(|p| p["id"] == AUTOHDR_PACKAGE) else {
                return Err(shaders::error(
                    "ReShade's package list no longer has AdvancedAutoHDR.",
                ));
            };
            shaders::install(&self.shaders_root(), package, &self.cancel).await?;
        }
        Ok(())
    }

    /// Move every game to the newest version with known sums; reshade.me is asked only so the panel can tell about a
    /// release that is not installable yet.
    async fn update(&self) -> Result<(), Error> {
        if self.setting("version") != "latest" {
            return Ok(());
        }
        self.check().await?;
        let known = release::fallback();
        if let Some(installed) = self.installed()
            && release::version_tuple(&json!(known))? > release::version_tuple(&json!(installed))?
        {
            let addon = self
                .release
                .borrow()
                .get("addon")
                .is_some_and(values::truthy);
            self.switch_build(known, addon).await?;
        }
        Ok(())
    }

    async fn setup(&self, addon: &Value, version: &Value, autohdr: &Value) -> Result<Value, Error> {
        let chosen = version
            .as_str()
            .filter(|v| release::versions().contains(v))
            .unwrap_or("latest");
        let changes = pairs([
            ("addon", json!(values::truthy(addon))),
            ("version", json!(chosen)),
        ]);
        if let Err(e) = self.save_settings(changes).await {
            if !e.is_os() {
                return Err(e);
            }
            return self.settings_failed(&e);
        }
        info!(
            "setup: addon={} version={} autohdr={}",
            values::str_of(addon),
            values::str_of(&self.setting("version")),
            values::str_of(autohdr)
        );
        let with_hdr = values::truthy(autohdr) && values::truthy(addon);
        self.job("Downloading ReShade…", false, Work::Setup(with_hdr))
            .await
    }

    async fn set_package(&self, pid: &Value, on: &Value) -> Result<Value, Error> {
        let package = self
            .packages
            .borrow()
            .iter()
            .flatten()
            .find(|p| values::eq(&p["id"], pid))
            .cloned();
        let Some(package) = package else {
            return Ok(fail(
                "That shader package is not in the list any more.",
                Some(self.state()?),
            ));
        };
        let name = values::str_of(&package["name"]);
        if values::truthy(on) {
            return self
                .job(
                    &format!("Downloading {name}…"),
                    false,
                    Work::InstallPackage(package),
                )
                .await;
        }
        self.job(
            &format!("Removing {name}…"),
            false,
            Work::RemovePackage(pid.clone()),
        )
        .await
    }

    async fn remove_data_now(&self) -> Result<(), Error> {
        {
            let manifest = self.manifest.borrow();
            if !manifest.problem.is_empty() {
                // which games still use the files is unknown: their ReShade.ini point at them
                return Err(install::error(manifest.problem.clone()));
            }
            if !manifest.entries.is_empty() {
                return Err(install::error(
                    "Turn ReShade off in all games first; they still use these files.",
                ));
            }
        }
        let roots = [self.reshade_root(), self.shaders_root(), self.renodx_root()];
        dk::blocking(move || {
            for path in roots {
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path)?;
            }
            Ok(())
        })
        .await?;
        self.release.borrow_mut().clear();
        self.save_release()?;
        *self.packages.borrow_mut() = None;
        Ok(())
    }

    // ---- games ---------------------------------------------------------------------------------------------------

    fn game(&self, appid: &Value) -> Option<Game> {
        let key = values::key(appid).ok().flatten()?; // `==`, not a dict lookup: a list matches nothing
        self.games
            .borrow()
            .iter()
            .find(|g| g.appid.to_string() == key)
            .cloned()
    }

    /// What the panel shows for one game: executables, the chosen one, bitness, API, AutoHDR, the RenoDX mod and
    /// ReShade's log.
    async fn get_game(&self, appid: &Value, exe: &Value, renodx: &Value) -> Result<Value, Error> {
        let Some(game) = self.game(appid) else {
            return Ok(fail(NOT_FOUND, None));
        };
        let walked = game.clone();
        let (mut candidates, anticheat) =
            tokio::task::spawn_blocking(move || games::inspect(&walked))
                .await
                .map_err(|e| Error::new("PanicException", e.to_string()))?;
        let key = game.appid.to_string();
        let entry = self.manifest.borrow().entry(&key).cloned();
        let wanted = match values::truthy(exe) {
            true => exe.clone(),
            false => entry
                .as_ref()
                .and_then(|e| e.get("exe"))
                .cloned()
                .unwrap_or(Value::Null),
        };
        let mut chosen = candidates
            .iter()
            .find(|c| values::eq(&c["exe"], &wanted))
            .cloned();
        if chosen.is_none()
            && let Some(entry) = &entry
        {
            // set up for an executable no longer offered: still show it
            let shown = object(json!({"exe": entry.get("exe"), "bits": entry.get("bits")}));
            candidates.insert(0, shown.clone());
            chosen = Some(shown);
        }
        let Some(chosen) = chosen.or_else(|| candidates.first().cloned()) else {
            // lasting: the panel shows the reason without Try again (UI.md §4)
            let answer = fail(
                "No Windows executable found in this game's folder (a native Linux game?).",
                None,
            );
            return Ok(with(answer, &pairs([("unsupported", json!(true))])));
        };
        let chosen_exe = chosen["exe"].as_str().unwrap_or("").to_owned();
        let exe_path = install::join(&game.install_dir, &chosen_exe);
        let probe = PathBuf::from(&exe_path);
        let (api, how) = tokio::task::spawn_blocking(move || games::detect_api(&probe))
            .await
            .map_err(|e| Error::new("PanicException", e.to_string()))?;
        let folder = install::dirname(&exe_path);
        let auto = self.renodx_match.borrow().get(&game.appid).cloned();
        let installed = match &entry {
            Some(e) => e.get("renodx").cloned().unwrap_or(json!("")),
            None => json!(""),
        };
        let mod_ = match (values::truthy(&installed), values::truthy(renodx)) {
            (true, _) => self.find_mod(&installed),
            (false, true) => self.find_mod(renodx),
            _ => auto.clone(),
        };
        let shown_mod = match mod_ {
            Some(Value::Object(mut m)) if !m.is_empty() => {
                let files = m
                    .get("files")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let mut names: Vec<&String> = files.keys().collect();
                names.sort();
                let host = renodx::host(files.get(&values::str_of(&chosen["bits"])));
                m.insert("files".into(), json!(names));
                m.insert("host".into(), json!(host));
                Value::Object(m)
            }
            _ => Value::Null,
        };
        let auto_name = auto
            .as_ref()
            .and_then(|a| a.get("name"))
            .cloned()
            .unwrap_or(json!(""));
        let log = {
            let folder = folder.clone();
            tokio::task::spawn_blocking(move || diag::reshade_log(&folder))
                .await
                .map_err(|e| Error::new("PanicException", e.to_string()))?
        };
        let others = {
            let set_up = entry.as_ref().and_then(|e| e.get("target_dir"));
            let folder = set_up.and_then(Value::as_str).unwrap_or(&folder).to_owned();
            let bits = chosen["bits"].as_u64().unwrap_or(0) as u32;
            let build = self.installed().unwrap_or_default();
            let build =
                release::dll_path(&self.reshade_root(), &build, self.addon_installed(), bits);
            let entry = entry.clone();
            let there = install::of_folder(&self.manifest.borrow(), &folder);
            dk::blocking(move || Ok(install::others(&folder, entry.as_ref(), &there, &build)))
                .await?
        };
        let field = |k: &str| {
            entry
                .as_ref()
                .and_then(|e| e.get(k))
                .cloned()
                .unwrap_or(Value::Null)
        };
        let mut extra = pairs([
            ("candidates", json!(candidates)),
            ("exe", chosen["exe"].clone()),
            ("bits", chosen["bits"].clone()),
            ("detected_api", json!(api)),
            ("detected_how", json!(how)),
            ("anticheat", json!(anticheat)),
            ("enabled", json!(entry.is_some())),
            ("api", field("api")),
            (
                "autohdr",
                json!(
                    entry
                        .as_ref()
                        .is_some_and(|e| e.get("autohdr").is_some_and(values::truthy))
                ),
            ),
            (
                "renodx",
                json!({"installed": installed, "auto": auto_name, "mod": shown_mod}),
            ),
            ("log", log),
        ]);
        if !others.is_empty() {
            extra.insert("others".into(), json!(others));
        }
        Ok(with(ok(None), &extra))
    }

    /// Set ReShade up for one game, with AutoHDR or a RenoDX mod (by its name in the list); when it already is with
    /// other choices, that is undone first. A RenoDX mod is downloaded again each time (snapshot builds). `replace`:
    /// another ReShade in the place of ours is set aside, and put back when the game is turned off.
    async fn enable_game(
        &self,
        appid: &Value,
        exe: &Value,
        api: &Value,
        autohdr: &Value,
        renodx_name: &Value,
        replace: bool,
    ) -> Result<Value, Error> {
        let Some(game) = self.game(appid) else {
            return Ok(fail(NOT_FOUND, None));
        };
        let Some(api) = api
            .as_str()
            .filter(|a| games::APIS.contains(a))
            .map(str::to_owned)
        else {
            return Ok(fail(
                "Pick the graphics API by hand: Vulkan games are not supported yet.",
                None,
            ));
        };
        let problem = self.manifest.borrow().problem.clone();
        if !problem.is_empty() {
            return Ok(fail(problem, None));
        }
        if self.installed().is_none() {
            return Ok(fail("Set up ReShade first.", None));
        }
        let hdr = values::truthy(autohdr);
        let addon = self.addon_installed();
        if hdr && !(addon && games::DXGI_APIS.contains(&api.as_str())) {
            return Ok(fail(
                "AutoHDR needs the add-on build and a DirectX 10/11/12 game.",
                None,
            ));
        }
        let mod_ = match values::truthy(renodx_name) {
            true => self.find_mod(renodx_name),
            false => None,
        };
        if values::truthy(renodx_name) && mod_.is_none() {
            return Ok(fail(
                "That RenoDX mod is no longer in the list; refresh it in Settings.",
                None,
            ));
        }
        if mod_.is_some() && !addon {
            return Ok(fail("RenoDX needs the add-on build (Settings).", None));
        }
        if mod_.is_some() && hdr {
            return Ok(fail(
                "Use RenoDX or AutoHDR, not both: together they tone-map twice.",
                None,
            ));
        }
        let Value::String(exe) = exe else {
            // os.path.join of anything but text
            return Err(Error::new(
                "TypeError",
                format!(
                    "expected str, bytes or os.PathLike object, not {}",
                    values::type_name(exe)
                ),
            ));
        };
        let install_dir = real(&game.install_dir);
        let path = real(&install::join(&install_dir, exe));
        if !path.starts_with(&format!("{install_dir}/")) || !Path::new(&path).is_file() {
            return Ok(fail(
                "That executable is not in the game's folder any more; close and reopen this menu.",
                None,
            ));
        }
        let probe = PathBuf::from(&path);
        let info = tokio::task::spawn_blocking(move || games::pe_info(&probe))
            .await
            .map_err(|e| Error::new("PanicException", e.to_string()))?;
        let Some(info) = info else {
            return Ok(fail("That file is not a Windows executable.", None));
        };
        let steam_root = self.paths.steam_root();
        let mut prefix = String::new();
        if install::WINE_APIS.contains(&api.as_str())
            && !values::truthy(&self.setting("use_launch_options"))
        {
            prefix = install::wine_prefix(&game, &steam_root);
            if prefix.is_empty() {
                return Ok(fail(
                    "Start the game once first, so Proton makes its Wine prefix; then turn ReShade on.",
                    None,
                ));
            }
        }
        let mut engine_ini = None;
        let mut ini_prefix_checked = String::new();
        let wanted_ini = mod_
            .as_ref()
            .and_then(|m| m.get("engine_ini"))
            .filter(|v| values::truthy(v))
            .cloned();
        if let Some(values) = wanted_ini {
            // an Unreal Engine game whose RenoDX mod wants HDR on in its Engine.ini
            let ini_prefix = match prefix.is_empty() {
                true => install::wine_prefix(&game, &steam_root),
                false => prefix.clone(),
            };
            let project = install::unreal_project(&install_dir, exe);
            if project.is_empty() {
                return Ok(fail(
                    "This game's Unreal Engine folders are not where DeckyReshade looks for them; add the \
                     Engine.ini lines from the RenoDX list by hand.",
                    None,
                ));
            }
            let ini = match ini_prefix.is_empty() {
                true => String::new(),
                false => install::engine_ini_path(&ini_prefix, &project),
            };
            if ini.is_empty() {
                return Ok(fail(
                    "Start the game once first, so it makes its settings folder; then turn the RenoDX mod on.",
                    None,
                ));
            }
            if install::prefix_in_use(&ini_prefix) {
                return Ok(fail(
                    "Close the game first: it writes its Engine.ini when it exits.",
                    None,
                ));
            }
            ini_prefix_checked = ini_prefix;
            engine_ini = Some(install::EngineIni {
                path: ini,
                values: object(values),
            });
        }
        info!(
            "enable {} '{}': {exe} {}-bit api={api} autohdr={} renodx={} prefix={} engine_ini={}",
            game.appid,
            game.name,
            info.bits,
            values::str_of(autohdr),
            values::repr(renodx_name),
            values::quoted(&prefix),
            engine_ini
                .as_ref()
                .map_or("None".into(), |i| values::quoted(&i.path))
        );
        let mut renodx_file: Option<String> = None;
        if let Some(m) = &mod_ {
            // before the lock: a download must not hold up other games, the report or session checks
            let link = m.get("files").and_then(|f| f.get(info.bits.to_string()));
            info!(
                "RenoDX: downloading {}",
                values::str_of(link.unwrap_or(&Value::Null))
            );
            match renodx::download(m, info.bits, &self.renodx_root(), &self.cancel).await {
                Ok(path) => {
                    renodx_file = path.file_name().map(|n| n.to_string_lossy().into_owned())
                }
                Err(e) if e.name() == "RenoDXError" => {
                    warn!("enable {}: {}", game.appid, e.message());
                    return Ok(fail(e.message(), None));
                }
                Err(e) => return Err(e),
            }
        }
        let key = game.appid.to_string();
        let choices = pairs([
            ("autohdr", json!(hdr)),
            ("renodx", renodx_name.clone()),
            (
                "renodx_file",
                renodx_file.as_ref().map_or(Value::Null, |f| json!(f)),
            ),
        ]);
        let _lock = self.lock.lock().await;
        // Re-check state after any unlocked RenoDX download to avoid TOCTOU races.
        if self.installed().is_none() {
            return Ok(fail("Set up ReShade first.", None));
        }
        if (hdr || mod_.is_some()) && !self.addon_installed() {
            return Ok(fail(
                "AutoHDR and RenoDX need the add-on build (ReShade version page).",
                None,
            ));
        }
        if !ini_prefix_checked.is_empty() && install::prefix_in_use(&ini_prefix_checked) {
            return Ok(fail(
                "Close the game first: it writes its Engine.ini when it exits.",
                None,
            ));
        }
        let before = self.manifest.borrow().entry(&key).cloned();
        // replaced once: not asked again when its tool has put the same file back since
        let target = install::dirname(&install::join(&game.install_dir, exe));
        let replace = replace
            || before.as_ref().is_some_and(|e| {
                e.get("target_dir") == Some(&json!(target))
                    && e.get("backups")
                        .is_some_and(|b| b.get(format!("{api}.dll")).is_some())
            });
        let result: Result<(), Error> = async {
            if hdr {
                self.ensure_autohdr().await?;
            }
            let mut again = None;
            // a renamed RenoDX snapshot counts as a change too, or the old add-on would stay beside the new one
            if let Some(entry) = &before {
                let get = |k: &str, default: Value| entry.get(k).cloned().unwrap_or(default);
                let same = values::eq(&get("exe", Value::Null), &json!(exe))
                    && values::eq(&get("api", Value::Null), &json!(api))
                    && entry.get("autohdr").is_some_and(values::truthy) == hdr
                    && values::eq(&get("renodx", json!("")), renodx_name)
                    && values::eq(&get("renodx_file", Value::Null), &choices["renodx_file"]);
                if !same {
                    again = Some(release::dll_path(
                        &self.reshade_root(),
                        &self.installed().unwrap_or_default(),
                        self.addon_installed(),
                        info.bits,
                    ));
                }
            }
            let sources = self.sources(&api, &json!(info.bits), hdr, renodx_file.as_deref())?;
            let settings = mod_
                .as_ref()
                .and_then(|m| m.get("settings"))
                .filter(|s| values::truthy(s))
                .and_then(Value::as_object)
                .cloned();
            let (game_, exe_, api_, shaders_dir) = (
                game.clone(),
                exe.clone(),
                api.clone(),
                self.shaders_root().to_string_lossy().into_owned(),
            );
            let (prefix_, bits, engine_ini) = (prefix.clone(), info.bits, engine_ini.take());
            self.change(move |m| {
                let setup = install::Setup {
                    game: &game_,
                    exe: &exe_,
                    api: &api_,
                    bits,
                    sources,
                    shaders_dir: &shaders_dir,
                    prefix: &prefix_,
                    preset: hdr.then(install::autohdr_preset),
                    hdr,
                    settings,
                    engine_ini,
                    replace,
                    choices,
                };
                match again {
                    Some(build) => install::set_up_again(m, &setup, &build),
                    None => install::enable(m, &setup),
                }
            })
            .await
        }
        .await;
        if let Err(e) = result {
            log_failure(&format!("enable {} failed", game.appid), &e);
            return Ok(fail(message(&e), None));
        }
        let wine = self
            .manifest
            .borrow()
            .entry(&key)
            .and_then(|e| e.get("wine"))
            .cloned()
            .unwrap_or(Value::Null);
        info!(
            "enable {} done, wine setting: {}",
            game.appid,
            values::str_of(&wine)
        );
        Ok(ok(None))
    }

    async fn disable_game(&self, appid: &Value) -> Result<Value, Error> {
        let problem = self.manifest.borrow().problem.clone();
        if !problem.is_empty() {
            // what was put where is unknown: nothing is removed blindly
            return Ok(fail(problem, None));
        }
        let kept = {
            let _lock = self.lock.lock().await;
            let appid_ = appid.clone();
            match self.change(move |m| install::disable(m, &appid_)).await {
                Ok(kept) => kept,
                Err(e) => {
                    // the game stays set up
                    log_failure(&format!("disable {} failed", values::str_of(appid)), &e);
                    return Ok(fail(message(&e), None));
                }
            }
        };
        info!(
            "disable {}: kept={}",
            values::str_of(appid),
            values::str_of(&json!(kept))
        );
        Ok(with(ok(None), &pairs([("kept", json!(kept))])))
    }

    fn session_started(&self, appid: &Value) -> Result<Value, Error> {
        let key = self.manifest.borrow().key(appid)?;
        if let Some(key) = &key {
            self.sessions.borrow_mut().insert(key.clone(), now());
            info!("session started: {}", values::str_of(appid));
        }
        Ok(with(ok(None), &pairs([("managed", json!(key.is_some()))])))
    }

    /// Whether ReShade ran in the session that just ended: its log in the game folder is the proof. One session
    /// without it is often a launcher closed early; twice in a row is worth a warning.
    async fn session_ended(&self, appid: &Value) -> Result<Value, Error> {
        let key = self.manifest.borrow().key(appid)?;
        let started = values::key(appid)?.and_then(|k| self.sessions.borrow_mut().remove(&k));
        let entry = key
            .as_ref()
            .and_then(|k| self.manifest.borrow().entry(k).cloned());
        let (Some(key), Some(entry), Some(started)) = (key, entry, started) else {
            let managed = self.manifest.borrow().key(appid)?.is_some();
            return Ok(with(ok(None), &pairs([("managed", json!(managed))])));
        };
        let target = entry["target_dir"].as_str().unwrap_or("").to_owned();
        let entry_probe = entry.clone();
        let (loaded, summary) = tokio::task::spawn_blocking(move || {
            (
                install::loaded_since(&entry_probe, started),
                diag::reshade_log(&target),
            )
        })
        .await
        .map_err(|e| Error::new("PanicException", e.to_string()))?;
        info!(
            "session ended: {} loaded={} log errors={}",
            values::str_of(appid),
            if loaded { "True" } else { "False" },
            values::str_of(&summary["errors"])
        );
        // AutoHDR that left the game in SDR is said once per game, not after every session
        let hdr_state = summary["autohdr"].as_str().unwrap_or("");
        let hdr_failed = loaded
            && entry.get("autohdr").is_some_and(values::truthy)
            && matches!(hdr_state, "off" | "no_hdr")
            && !entry.get("autohdr_warned").is_some_and(values::truthy);
        let missed = {
            let _lock = self.lock.lock().await;
            let mut manifest = self.manifest.borrow_mut();
            let missed = match loaded {
                true => json!(0),
                false => plus_one(entry.get("missed"))?,
            };
            if let Some(Value::Object(stored)) = manifest.entries.get_mut(&key) {
                stored.insert("missed".into(), missed.clone());
                if hdr_failed {
                    stored.insert("autohdr_warned".into(), json!(true));
                }
            }
            if let Err(e) = manifest.save() {
                // only a counter: the answer matters more
                if !(e.is_os() || e.name() == "InstallError") {
                    return Err(e);
                }
                warn!("session ended: {}: not saved: {e}", values::str_of(appid));
            }
            missed
        };
        let name = values::str_of(&entry["name"]);
        if hdr_failed {
            warn!("AutoHDR in {}: {hdr_state}", values::str_of(appid));
            let warning = match hdr_state {
                "no_hdr" => {
                    format!("{name} ran without HDR: turn on HDR in Steam's display settings.")
                }
                _ => format!(
                    "AutoHDR could not switch {name} to HDR: the add-on does not work with every game. Turn AutoHDR \
                     off for it, or use a RenoDX mod if the game has one."
                ),
            };
            return Ok(with(
                ok(None),
                &pairs([
                    ("managed", json!(true)),
                    ("loaded", json!(true)),
                    ("warning", json!(warning)),
                ]),
            ));
        }
        if loaded || missed.as_f64().is_some_and(|m| m < 2.0) {
            return Ok(with(
                ok(None),
                &pairs([("managed", json!(true)), ("loaded", json!(loaded))]),
            ));
        }
        warn!(
            "ReShade did not load in {} twice: {} {}",
            values::str_of(appid),
            values::str_of(&entry["exe"]),
            values::str_of(&entry["api"])
        );
        let how = match values::truthy(&self.setting("use_launch_options")) {
            true => "or check that its launch options still have the line DeckyReshade gives",
            false => {
                "or turn on \"Use launch options\" in Settings and paste the line it gives into the game's launch \
                 options"
            }
        };
        let warning = format!(
            "ReShade did not start in {name} twice in a row. Pick another executable or graphics API for it in \
             DeckyReshade, {how}."
        );
        Ok(with(
            ok(None),
            &pairs([
                ("managed", json!(true)),
                ("loaded", json!(false)),
                ("warning", json!(warning)),
            ]),
        ))
    }

    // ---- logs ----------------------------------------------------------------------------------------------------

    /// The end of the plugin's log and, for a game, of its ReShade.log: beside ReShade when set up, else beside exe.
    async fn get_logs(&self, appid: &Value, exe: &Value) -> Result<Value, Error> {
        let key = self.manifest.borrow().key(appid)?;
        let mut folder = String::new();
        if let Some(key) = key {
            folder = self
                .manifest
                .borrow()
                .entry(&key)
                .and_then(|e| e.get("target_dir"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
        } else if let Some(game) = self.game(appid)
            && values::truthy(exe)
        {
            let Value::String(exe) = exe else {
                return Err(Error::new(
                    "TypeError",
                    format!(
                        "expected str, bytes or os.PathLike object, not {}",
                        values::type_name(exe)
                    ),
                ));
            };
            let install_dir = real(&game.install_dir);
            let path = real(&install::join(&install_dir, exe));
            if path.starts_with(&format!("{install_dir}/")) {
                folder = install::dirname(&path);
            }
        }
        let (plugin, game_log) = tokio::task::spawn_blocking(move || {
            let plugin = diag::tail(&diag::plugin_log_path(), 300);
            let game_log = match folder.is_empty() {
                true => String::new(),
                false => diag::tail(&Path::new(&folder).join(install::LOG), 200),
            };
            (plugin, game_log)
        })
        .await
        .map_err(|e| Error::new("PanicException", e.to_string()))?;
        Ok(with(
            ok(None),
            &pairs([("plugin", json!(plugin)), ("reshade", json!(game_log))]),
        ))
    }

    async fn report(&self) -> Result<PathBuf, Error> {
        let (header, entries, home) = {
            let release = self.release.borrow();
            let get = |k: &str| release.get(k).cloned().unwrap_or(Value::Null);
            let packages = shaders::installed(&self.shaders_root());
            let header = [
                ("Plugin", self.version.clone()),
                ("System", diag::os_release(Path::new("/etc/os-release"))),
                (
                    "Settings",
                    values::str_of(&Value::Object(self.settings.borrow().clone())),
                ),
                (
                    "ReShade",
                    format!(
                        "{} addon={} latest={} check_error={}",
                        self.installed().unwrap_or_else(|| "None".into()),
                        values::str_of(&get("addon")),
                        values::str_of(&get("latest")),
                        values::repr(&release.get("check_error").cloned().unwrap_or(json!("")))
                    ),
                ),
                (
                    "AutoHDR files",
                    if self.autohdr_ready(&packages) {
                        "True"
                    } else {
                        "False"
                    }
                    .into(),
                ),
                (
                    "Shader packages",
                    if packages.is_empty() {
                        "none".into()
                    } else {
                        packages.join(", ")
                    },
                ),
                ("Library", format!("{} games", self.games.borrow().len())),
            ];
            let entries: Vec<(String, Value)> = self
                .manifest
                .borrow()
                .entries
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            (header, entries, self.paths.home.clone())
        };
        dk::blocking(move || {
            let mut games = vec![];
            for (appid, e) in &entries {
                let get = |k: &str, default: Value| e.get(k).cloned().unwrap_or(default);
                let target = e["target_dir"].as_str().unwrap_or("").to_owned();
                let mut files: Vec<String> = e
                    .get("files")
                    .and_then(Value::as_object)
                    .map(|f| f.keys().cloned().collect())
                    .unwrap_or_default();
                files.sort();
                let details = vec![
                    ("appid", serde_json::from_str(appid).unwrap_or(json!(appid))),
                    ("folder", e["target_dir"].clone()),
                    ("exe", e["exe"].clone()),
                    ("bits", e["bits"].clone()),
                    ("api", e["api"].clone()),
                    ("autohdr", get("autohdr", json!(false))),
                    ("renodx", get("renodx", json!(""))),
                    ("files", json!(files)),
                    ("wine setting", get("wine", Value::Null)),
                    ("missed sessions", get("missed", json!(0))),
                    ("log", diag::reshade_log(&target)),
                ];
                let tail = diag::tail(&Path::new(&target).join(install::LOG), 80);
                games.push((values::str_of(&e["name"]), details, tail));
            }
            let (stamp, now) = local_stamps();
            let text = diag::report(
                &now,
                &header,
                &games,
                &diag::tail(&diag::plugin_log_path(), 400),
            );
            // a report is shared: no account name in its paths
            let text = diag::without_home(&text, &home.to_string_lossy());
            let path =
                dk::update::downloads_dir(&home).join(format!("DeckyReshade-report-{stamp}.txt"));
            let options = dk::fs::WriteOptions {
                mode: Some(0o644),
                ..Default::default()
            };
            dk::fs::write_atomic(&path, dk::fs::Content::Bytes(text.as_bytes()), &options)?;
            Ok(path)
        })
        .await
    }

    /// A text report in the Downloads folder, for a bug report.
    async fn save_report(&self) -> Result<Value, Error> {
        let saved = {
            let _lock = self.lock.lock().await; // the manifest is not read while a game is being changed
            self.report().await
        };
        match saved {
            Ok(path) => {
                info!("report saved to Downloads");
                Ok(with(
                    ok(None),
                    &pairs([("path", json!(path.to_string_lossy()))]),
                ))
            }
            Err(e) if e.is_os() => {
                error!("report failed: {e}");
                Ok(fail(
                    format!("The report could not be saved ({}).", e.shown()),
                    None,
                ))
            }
            Err(e) => Err(e),
        }
    }

    /// Copying game files and hashing them, off the thread that answers the panel, as Python's `asyncio.to_thread`.
    /// The caller holds `lock`; the others read the list as it was until this ends, also when it fails.
    async fn change<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Manifest) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let mut manifest = self.manifest.borrow().clone();
        let done = tokio::task::spawn_blocking(move || {
            let result = work(&mut manifest);
            (manifest, result)
        })
        .await;
        match done {
            Ok((manifest, result)) => {
                *self.manifest.borrow_mut() = manifest;
                result
            }
            // an unexpected error that still ends the job, as Python's `_job` catching every Exception
            Err(e) => Err(Error::new("PanicException", e.to_string())),
        }
    }

    /// `_unload`: downloads in flight are cancelled, background tasks stop and no job starts any more.
    fn unload(&self) {
        self.stopping.set(true);
        self.cancel.cancel();
        self.updates.close();
        for task in self.tasks.borrow_mut().drain(..) {
            task.abort();
        }
        info!("unloaded");
    }
}

/// What the panel says after a switch that did not reach every game; empty when it did.
fn switch_note(version: &str, done: &install::Refreshed) -> String {
    let mut notes = vec![];
    if !done.failed.is_empty() {
        notes.push(format!(
            "ReShade {version} is in use, but these games still have the old one: {}. Turn ReShade off and on again there.",
            done.failed.join(", ")
        ));
    }
    if !done.left.is_empty() {
        notes.push(format!(
            "Not updated to ReShade {version}, because their ReShade file is not the plugin's: {}. Open the game's page \
             to see what to do.",
            done.left.join(", ")
        ));
    }
    notes.join(" ")
}

/// `{name: file}` of one game's ReShade build (Python's `_sources`).
fn sources(
    reshade_root: &Path,
    renodx_root: &Path,
    api: &str,
    bits: &Value,
    autohdr: bool,
    renodx_file: Option<&str>,
    (version, addon): (String, bool),
) -> Result<Vec<(String, String)>, Error> {
    let Some(bits) = bits
        .as_u64()
        .map(|b| b as u32)
        .filter(|b| matches!(b, 32 | 64))
    else {
        return Err(Error::new("KeyError", values::str_of(bits)));
    };
    let s = |p: PathBuf| p.to_string_lossy().into_owned();
    let mut out = vec![
        (
            format!("{api}.dll"),
            s(release::dll_path(reshade_root, &version, addon, bits)),
        ),
        (
            install::COMPILER.into(),
            s(release::compiler_path(reshade_root, bits)),
        ),
    ];
    if autohdr {
        out.push((
            format!("AutoHDR.addon{bits}"),
            s(release::autohdr_path(reshade_root, bits)),
        ));
    }
    if let Some(file) = renodx_file {
        out.push((file.to_owned(), s(renodx_root.join(file))));
    }
    Ok(out)
}

/// `os.path.realpath` of a text path.
fn real(path: &str) -> String {
    let path = std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path));
    dk::fs::realpath(&path).to_string_lossy().into_owned()
}

/// `entry.get("missed", 0) + 1`.
fn plus_one(missed: Option<&Value>) -> Result<Value, Error> {
    Ok(match missed {
        None => json!(1),
        Some(Value::Bool(b)) => json!(i64::from(*b) + 1),
        Some(Value::Number(n)) if n.is_f64() => json!(n.as_f64().unwrap_or(0.0) + 1.0),
        Some(Value::Number(n)) => match n.as_i64() {
            Some(i) => json!(i + 1),
            None => json!(n.as_u64().unwrap_or(0).saturating_add(1)),
        },
        Some(other) => {
            return Err(Error::new(
                "TypeError",
                format!(
                    "can only concatenate {} (not \"int\") to {}",
                    values::type_name(other),
                    values::type_name(other)
                ),
            ));
        }
    })
}

fn pairs<const N: usize>(items: [(&str, Value); N]) -> Map<String, Value> {
    items.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn spawn(plugin: &Rc<Reshade>, task: impl std::future::Future<Output = ()> + 'static) {
    let handle = tokio::task::spawn_local(task);
    plugin.tasks.borrow_mut().push(handle);
}

fn plugin(reshade: Rc<Reshade>, ready: Ready) -> Plugin {
    let rpc = Boundary::new(Some(ready.clone())).log_to(diag::log);
    let r = || reshade.clone();
    Plugin::new()
        .rpc(&rpc, "get_state", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { Ok(ok(Some(s.state()?))) }
            }
        })
        .rpc(&rpc, "set_setting", &["key", "value"], &[], {
            let s = r();
            move |[k, v]| {
                let s = s.clone();
                async move { s.set_setting(&k, &v).await }
            }
        })
        .rpc(&rpc, "set_version", &["version"], &[], {
            let s = r();
            move |[v]| {
                let s = s.clone();
                async move { s.set_version(&v).await }
            }
        })
        .rpc(&rpc, "scan_games", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { s.scan_games().await }
            }
        })
        .rpc(&rpc, "refresh_renodx", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { s.refresh_renodx().await }
            }
        })
        .rpc(&rpc, "get_renodx_mods", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { Ok(s.get_renodx_mods()) }
            }
        })
        .rpc(&rpc, "setup", &["addon", "version", "autohdr"], &[], {
            let s = r();
            move |[a, v, h]| {
                let s = s.clone();
                async move { s.setup(&a, &v, &h).await }
            }
        })
        .rpc(&rpc, "check_reshade", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { s.check().await.and_then(|_| Ok(ok(Some(s.state()?)))) }
            }
        })
        .rpc(&rpc, "update_reshade", &[], &[("quiet", json!(false))], {
            let s = r();
            move |[q]| {
                let s = s.clone();
                async move {
                    s.job(
                        "Checking for a new ReShade…",
                        values::truthy(&q),
                        Work::Update,
                    )
                    .await
                }
            }
        })
        .rpc(&rpc, "load_packages", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move {
                    s.job(
                        "Loading the shader package list…",
                        false,
                        Work::LoadPackages,
                    )
                    .await
                }
            }
        })
        .rpc(&rpc, "set_package", &["pid", "on"], &[], {
            let s = r();
            move |[p, o]| {
                let s = s.clone();
                async move { s.set_package(&p, &o).await }
            }
        })
        .rpc(&rpc, "update_shaders", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { s.job("Updating shaders…", false, Work::UpdateShaders).await }
            }
        })
        .rpc(&rpc, "remove_data", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move {
                    s.job("Removing downloaded files…", false, Work::RemoveData)
                        .await
                }
            }
        })
        .rpc(
            &rpc,
            "get_game",
            &["appid"],
            &[("exe", json!("")), ("renodx", json!(""))],
            {
                let s = r();
                move |[a, e, r]| {
                    let s = s.clone();
                    async move { s.get_game(&a, &e, &r).await }
                }
            },
        )
        .rpc(
            &rpc,
            "enable_game",
            &["appid", "exe", "api", "autohdr", "renodx"],
            &[("replace", json!(false))],
            {
                let s = r();
                move |[a, e, p, h, r, replace]| {
                    let s = s.clone();
                    async move {
                        s.enable_game(&a, &e, &p, &h, &r, replace == json!(true))
                            .await
                    }
                }
            },
        )
        .rpc(&rpc, "disable_game", &["appid"], &[], {
            let s = r();
            move |[a]| {
                let s = s.clone();
                async move { s.disable_game(&a).await }
            }
        })
        .rpc(&rpc, "session_started", &["appid"], &[], {
            let s = r();
            move |[a]| {
                let s = s.clone();
                async move { s.session_started(&a) }
            }
        })
        .rpc(&rpc, "session_ended", &["appid"], &[], {
            let s = r();
            move |[a]| {
                let s = s.clone();
                async move { s.session_ended(&a).await }
            }
        })
        .rpc(
            &rpc,
            "get_logs",
            &[],
            &[("appid", json!(0)), ("exe", json!(""))],
            {
                let s = r();
                move |[a, e]| {
                    let s = s.clone();
                    async move { s.get_logs(&a, &e).await }
                }
            },
        )
        .rpc(&rpc, "save_report", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { s.save_report().await }
            }
        })
        .rpc(&rpc, "check_for_updates", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { Ok(s.updates.check(true).await) }
            }
        })
        .rpc(&rpc, "perform_update", &["expected_version"], &[], {
            let s = r();
            move |[v]| {
                let s = s.clone();
                async move { Ok(s.updates.download(&values::str_of(&v)).await) }
            }
        })
        .on_main({
            let main = r();
            move || async move {
                let started = main.start();
                ready.set(); // also after a failure: calls then answer instead of hanging
                if let Err(e) = started {
                    error!("start: {e}");
                    return;
                }
                let s = main.clone();
                spawn(&main, async move {
                    if let Err(e) = s.scan_games().await {
                        error!("startup scan: {e}");
                    }
                });
                let fetched_at = main
                    .renodx
                    .borrow()
                    .get("fetched_at")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                let format = main.renodx.borrow().get("format").cloned();
                if now() - fetched_at > CHECK_EVERY
                    || format.is_none_or(|f| !values::eq(&f, &json!(RENODX_FORMAT)))
                {
                    let s = main.clone();
                    spawn(&main, async move {
                        if let Err(e) = s.refresh_renodx().await {
                            error!("RenoDX refresh: {e}");
                        }
                    });
                }
                let checked_at = main
                    .release
                    .borrow()
                    .get("checked_at")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                if main.installed().is_some()
                    && main.setting("version") == "latest"
                    && now() - checked_at > CHECK_EVERY
                {
                    let s = main.clone();
                    spawn(&main, async move {
                        if let Err(e) = s
                            .job("Checking for a new ReShade…", true, Work::Update)
                            .await
                        {
                            error!("startup update: {e}");
                        }
                    });
                }
            }
        })
        .on_unload({
            let unload = r();
            move || async move { unload.unload() }
        })
        // Decky runs this on every plugin *update* too (an update is uninstall + install), so tearing games down here
        // would switch ReShade off everywhere on each update. "Turn off ReShade in all games" in the panel is the
        // cleanup before a real uninstall.
        .on_uninstall({
            let uninstall = r();
            move || async move {
                info!(
                    "uninstall/update: leaving {} game(s) set up",
                    uninstall.manifest.borrow().entries.len()
                );
            }
        })
}

fn main() {
    // without these folders every path would be relative to wherever the process was started
    let folders = (
        dk::user_home(),
        dk::plugin::plugin_dir(),
        dk::plugin::settings_dir(),
        dk::plugin::runtime_dir(),
    );
    let (Ok(home), Some(plugin_dir), Some(settings_dir), Some(data_dir)) = folders else {
        eprintln!(
            "DeckyReshade cannot start: Decky did not say where the home, plugin, settings and data folders are"
        );
        std::process::exit(1);
    };
    let paths = Paths {
        home,
        plugin_dir,
        settings_dir,
        data_dir,
    };
    plugin(Rc::new(Reshade::new(paths)), Ready::new()).run()
}

#[cfg(test)]
mod tests;
