// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! What the panel's calls do: the settings, the library, the ReShade version in use and the state the panel shows.
//! The jobs (downloads) are in jobs.rs, the calls for one game in game.rs, logs and the report in report.rs.

mod game;
mod jobs;
mod report;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use dk::net::Cancel;
use dk::rpc::{fail, ok, with};
use dk::update::{Config, Updates};
use dk::{Error, json};
use serde_json::{Map, Value};

use crate::games::{self, Game};
use crate::install::{self, Manifest};
use crate::{diag, release, renodx, shaders, values};
use game::{real, sources};
pub use jobs::Work;

const REPOSITORY: &str = "Rayekkk/DeckyReshade";
const CHECK_EVERY: f64 = 24.0 * 3600.0;
/// 2: engine-wide mods, 3: notes without the engine, 4: Engine.ini and settings; older: fetched again
const RENODX_FORMAT: i64 = 4;
/// the effect that turns SDR into HDR, from ReShade's package list
const AUTOHDR_PACKAGE: &str = "advancedautohdr-by-pumbo";
/// Failures whose text is written for the user; any other is only in the log (its text may hold a path).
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
        false => dk::rpc::UNEXPECTED.to_owned(),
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

/// Where the plugin reads and writes; a test points them elsewhere.
pub struct Paths {
    pub home: PathBuf,
    pub plugin_dir: PathBuf,
    pub settings_dir: PathBuf,
    pub data_dir: PathBuf,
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

/// The plugin's state between calls (`self` in Python).
pub struct Reshade {
    paths: Paths,
    version: String,
    pub updates: Updates,
    pub manifest: RefCell<Manifest>,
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
    pub fn new(paths: Paths) -> Self {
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
    pub fn start(&self) -> Result<(), Error> {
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

    /// What runs beside the calls from the start: the library, RenoDX's list and a new ReShade.
    pub fn start_tasks(self: &Rc<Self>) {
        let s = self.clone();
        spawn(self, async move {
            if let Err(e) = s.scan_games().await {
                error!("startup scan: {e}");
            }
        });
        let fetched_at = self
            .renodx
            .borrow()
            .get("fetched_at")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let format = self.renodx.borrow().get("format").cloned();
        if now() - fetched_at > CHECK_EVERY
            || format.is_none_or(|f| !values::eq(&f, &json!(RENODX_FORMAT)))
        {
            let s = self.clone();
            spawn(self, async move {
                if let Err(e) = s.refresh_renodx().await {
                    error!("RenoDX refresh: {e}");
                }
            });
        }
        let checked_at = self
            .release
            .borrow()
            .get("checked_at")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        if self.installed().is_some()
            && self.setting("version") == "latest"
            && now() - checked_at > CHECK_EVERY
        {
            let s = self.clone();
            spawn(self, async move {
                if let Err(e) = s
                    .job("Checking for a new ReShade…", true, Work::Update)
                    .await
                {
                    error!("startup update: {e}");
                }
            });
        }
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

    pub fn state(&self) -> Result<Value, Error> {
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

    pub async fn set_setting(&self, key: &Value, value: &Value) -> Result<Value, Error> {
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

    pub async fn set_version(&self, version: &Value) -> Result<Value, Error> {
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

    pub async fn scan_games(&self) -> Result<Value, Error> {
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
    pub async fn refresh_renodx(&self) -> Result<Value, Error> {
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
    pub fn get_renodx_mods(&self) -> Value {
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
    pub fn unload(&self) {
        self.stopping.set(true);
        self.cancel.cancel();
        self.updates.close();
        for task in self.tasks.borrow_mut().drain(..) {
            task.abort();
        }
        info!("unloaded");
    }
}

fn pairs<const N: usize>(items: [(&str, Value); N]) -> Map<String, Value> {
    items.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn spawn(plugin: &Rc<Reshade>, task: impl std::future::Future<Output = ()> + 'static) {
    let handle = tokio::task::spawn_local(task);
    plugin.tasks.borrow_mut().push(handle);
}

#[cfg(test)]
mod tests;
