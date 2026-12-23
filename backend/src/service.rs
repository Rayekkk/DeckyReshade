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
use dk::rpc::{fail, ok};
use dk::update::{Channel, Config, Updates};
use dk::{Error, json};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::games::{self, Game};
use crate::install;
use crate::manifest::{Choices, Entry, Manifest};
use crate::renodx::Mod;
use crate::saved::{RENODX_FORMAT, Release, RenodxList, Settings};
use crate::shaders::Package;
use crate::{diag, paths, release, renodx, shaders};
use game::inside;
use jobs::Work;

const REPOSITORY: &str = "Rayekkk/DeckyReshade";
const CHECK_EVERY: f64 = 24.0 * 3600.0;
/// the effect that turns SDR into HDR, from ReShade's package list
const AUTOHDR_PACKAGE: &str = "advancedautohdr-by-pumbo";
const NOT_FOUND: &str = "Game not found; close and reopen this menu to rescan the library.";

/// What the panel says about a failure: a refusal is written for the user; any other is only in the log (its text may
/// hold a path).
fn message(e: &Error) -> &str {
    match e.is_refusal() {
        true => e.message(),
        false => dk::rpc::UNEXPECTED,
    }
}

/// A refusal as a warning; anything else as an error.
fn log_failure(what: &str, e: &Error) {
    match e.is_refusal() {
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

/// Whether version a is newer than version b; not when either is missing or no version.
fn newer(a: Option<&str>, b: Option<&str>) -> bool {
    let numbers = |version: Option<&str>| version.and_then(release::version_tuple);
    numbers(a)
        .zip(numbers(b))
        .is_some_and(|(newer, older)| newer > older)
}

/// The download the panel follows.
#[derive(Clone, Debug, Default, Serialize)]
struct Job {
    /// "" when none runs
    task: String,
    /// why the last one failed, or what it still has to say; shown until the user dismisses it
    error: String,
}

/// The plugin's state between calls.
pub struct Reshade {
    paths: Paths,
    version: String,
    pub updates: Updates,
    pub manifest: RefCell<Manifest>,
    settings: RefCell<Settings>,
    release: RefCell<Release>,
    /// kept between restarts
    renodx: RefCell<RenodxList>,
    /// appid -> its mod, for the library
    renodx_match: RefCell<HashMap<u64, Mod>>,
    games: RefCell<Vec<Game>>,
    scanned: Cell<bool>,
    /// appid -> session start (epoch s)
    sessions: RefCell<HashMap<u64, f64>>,
    job: RefCell<Job>,
    /// what a job that worked still has to say; shown like its error
    note: RefCell<String>,
    /// the shader package list, loaded when needed
    packages: RefCell<Option<Vec<Package>>>,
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
        let version = dk::plugin_version(&paths.plugin_dir, env!("CARGO_PKG_VERSION"));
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
            settings: RefCell::default(),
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

    fn build(&self) -> Build {
        let release = self.release.borrow();
        Build {
            root: self.reshade_root(),
            renodx_root: self.renodx_root(),
            version: release.version.clone().unwrap_or_default(),
            addon: release.addon.unwrap_or(false),
        }
    }

    /// `start`, in a task of its own: after a panic in it the calls still work, on what was read by then.
    pub async fn start_safely(self: &Rc<Self>) {
        let plugin = self.clone();
        if tokio::task::spawn_local(async move { plugin.start() })
            .await
            .is_err()
        {
            error!("start: {}", dk::panicked());
        }
    }

    /// Everything before the background tasks.
    pub fn start(&self) {
        // first: the calls need them, whatever comes of the rest
        *self.settings.borrow_mut() = Settings::load(&self.settings_path());
        *self.release.borrow_mut() = Release::load(&self.release_path());
        *self.renodx.borrow_mut() = RenodxList::load(&self.renodx_path());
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
                        match shaders::finish(&entry.path()) {
                            Ok(()) => std::fs::remove_dir_all(entry.path()),
                            Err(e) => {
                                error!("{name} is left for the next start: {e}");
                                Ok(())
                            }
                        }
                    }
                    () if !folder && name.ends_with(".new") => std::fs::remove_file(entry.path()),
                    () => Ok(()),
                };
            }
        }
        // a lost settings file, or a switch to the add-on build that was cut off: some online games do not allow that
        // build, so no start puts it into the games; the setting shows the one they have
        if self.installed().is_some() && !self.addon_installed() {
            self.settings.borrow_mut().addon = false;
        }
        for name in install::finish(&mut self.manifest.borrow_mut()) {
            info!("{name}: turning ReShade on or off was cut off; it is off now");
        }
        let manifest = self.manifest.borrow();
        if !manifest.recovered.is_empty() {
            warn!("manifest.json: {}", manifest.recovered);
        }
        if !manifest.problem.is_empty() {
            error!("manifest.json: {}", manifest.problem);
            self.job.borrow_mut().error = manifest.problem.clone();
        }
        let release = self.release.borrow();
        info!(
            "DeckyReshade {} on {}: settings={} reshade={} addon={} games set up={}",
            self.version,
            diag::os_release(Path::new("/etc/os-release")),
            self.settings.borrow().view(),
            release.version.as_deref().unwrap_or("none"),
            release.addon.unwrap_or(false),
            manifest.entries.len()
        );
    }

    /// What runs beside the calls from the start: the library, RenoDX's list and a new ReShade.
    pub fn start_tasks(self: &Rc<Self>) {
        let s = self.clone();
        spawn(self, async move {
            if let Err(e) = s.clone().scan_games(()).await {
                error!("startup scan: {e}");
            }
            // after the scan has followed the games that moved: an update skips one that is not at its old place
            if s.switch_unfinished() {
                s.job("Finishing the ReShade switch…", false, Work::ApplyVersion)
                    .await;
            } else if s.update_due() {
                s.job("Checking for a new ReShade…", true, Work::Update)
                    .await;
            }
        });
        let (fetched_at, format) = {
            let list = self.renodx.borrow();
            (list.fetched_at, list.format)
        };
        if is_old(fetched_at) || format != Some(RENODX_FORMAT) {
            let s = self.clone();
            spawn(self, async move {
                if let Err(e) = s.refresh_renodx(()).await {
                    error!("RenoDX refresh: {e}");
                }
            });
        }
    }

    /// Whether a switch of the build or version was cut off after its setting was saved: games still have the other one.
    fn switch_unfinished(&self) -> bool {
        let settings = self.settings.borrow();
        self.manifest.borrow().problem.is_empty()
            && self.installed().is_some_and(|installed| {
                settings.addon != self.addon_installed()
                    || (settings.version != "latest" && settings.version != installed)
            })
    }

    /// With "latest": reshade.me is asked once a day, and a newer ReShade that came with a plugin update waits for
    /// nothing.
    fn update_due(&self) -> bool {
        let installed = self.installed();
        installed.is_some()
            && self.manifest.borrow().problem.is_empty() // no game can be moved, and a job would clear that message
            && self.settings.borrow().version == "latest"
            && (is_old(self.release.borrow().checked_at)
                || newer(Some(release::fallback()), installed.as_deref()))
    }

    // ---- state ---------------------------------------------------------------------------------------------------

    fn addon_installed(&self) -> bool {
        self.release.borrow().addon.unwrap_or(false)
    }

    /// The ReShade version games use, when its files are all there.
    fn installed(&self) -> Option<String> {
        let release = self.release.borrow();
        let version = release.version.as_ref()?;
        let variant = release::variant(version, release.addon.unwrap_or(false));
        release::is_complete(&self.reshade_root().join(variant)).then(|| version.clone())
    }

    fn autohdr_ready(&self, packages: &[String]) -> bool {
        [32, 64]
            .iter()
            .all(|b| release::autohdr_path(&self.reshade_root(), *b).is_file())
            && packages.iter().any(|p| p == AUTOHDR_PACKAGE)
    }

    fn match_renodx(&self) {
        let mods = &self.renodx.borrow().mods;
        let tables = renodx::index(mods);
        let games = self.games.borrow();
        let found = games.iter().filter_map(|game| {
            let found = renodx::find(&game.name, mods, &tables)?;
            Some((game.appid, mods[found].clone()))
        });
        *self.renodx_match.borrow_mut() = found.collect();
    }

    pub fn state(&self) -> Value {
        let release = self.release.borrow();
        let latest = release.latest.as_deref();
        let installed = self.installed();
        let known = release::fallback();
        let packages = shaders::installed(&self.shaders_root());
        let renodx = self.renodx.borrow();
        let matched = self.renodx_match.borrow();
        let games = self.games.borrow();
        let games = games.iter().map(|g| {
            let status = matched.get(&g.appid).map(|m| &m.status);
            json!({"appid": g.appid, "name": g.name, "nonsteam": g.nonsteam, "renodx": status})
        });
        let manifest = self.manifest.borrow();
        let mut enabled: Vec<(&u64, &Entry)> = manifest.entries.iter().collect();
        enabled.sort_by_cached_key(|(_, e)| e.name.to_lowercase());
        let enabled = enabled.into_iter().map(|(appid, e)| {
            json!({"appid": appid, "name": e.name, "api": e.api, "exe": e.exe, "bits": e.bits,
                   "autohdr": e.choices.autohdr, "renodx": e.choices.renodx})
        });
        let launch = games::APIS.iter().map(|api| {
            let options = install::launch_options(api);
            ((*api).to_owned(), json!(options))
        });
        let settings = self.settings.borrow();
        json!({
            "version": self.version,
            "home": self.paths.home.to_string_lossy(), // the About page shows a saved update as ~/…
            "reshade": {
                "installed": installed,
                "addon": release.addon.unwrap_or(false),
                "latest": latest,
                "known": known,
                "newer_than_known": latest.filter(|latest| newer(Some(latest), Some(known))),
                "update_available":
                    settings.version == "latest" && newer(Some(known), installed.as_deref()),
                "check_error": release.check_error.as_deref().unwrap_or(""),
                "versions": release::versions(),
                "autohdr_ready": self.autohdr_ready(&packages),
            },
            "job": *self.job.borrow(),
            "settings": settings.view(),
            "launch_options": launch.collect::<Map<_, _>>(),
            "renodx": {"count": renodx.mods.len(), "error": renodx.error,
                       "fetched_at": renodx.fetched_at.map_or(json!(0), |at| json!(at))},
            "scanned": self.scanned.get(),
            "games": games.collect::<Vec<_>>(),
            "enabled": enabled.collect::<Vec<_>>(),
            "shaders": {"installed": packages, "packages": *self.packages.borrow()},
        })
    }

    pub async fn get_state(self: Rc<Self>, (): ()) -> Result<Value, Error> {
        Ok(ok(Some(self.state())))
    }

    /// The settings with changes, written first: memory changes only once the file has them.
    async fn save_settings(&self, change: impl FnOnce(&mut Settings)) -> Result<(), Error> {
        let _lock = self.settings_lock.lock().await; // each write starts from what the one before it saved
        let mut settings = self.settings.borrow().clone();
        change(&mut settings);
        settings.save(&self.settings_path()).map_err(|e| {
            error!("settings not saved: {e}");
            Error::refusal(format!("The settings could not be saved ({}).", e.shown()))
        })?;
        info!("settings: {}", settings.view());
        *self.settings.borrow_mut() = settings;
        Ok(())
    }

    fn save_release(&self) -> Result<(), Error> {
        self.release.borrow_mut().save(&self.release_path())
    }

    /// A refusal of a call that always answers with the state.
    fn refused(&self, why: impl std::fmt::Display) -> Result<Value, Error> {
        Ok(fail(why, Some(self.state())))
    }

    pub async fn set_setting(self: Rc<Self>, (key, value): (String, bool)) -> Result<Value, Error> {
        let set = |settings: &mut Settings, value: bool| match key.as_str() {
            "addon" => settings.addon = value,
            _ => settings.use_launch_options = value,
        };
        if !matches!(key.as_str(), "addon" | "use_launch_options") {
            return self.refused("Unknown setting.");
        }
        let before = self.settings.borrow().addon;
        if let Err(e) = self.save_settings(|settings| set(settings, value)).await {
            return self.refused(e.message());
        }
        let job_running = !self.job.borrow().task.is_empty();
        if key == "addon"
            && let Some(version) = self.installed()
            && (value != self.addon_installed() || job_running)
        {
            let work = Work::SwitchBuild(version, value);
            let result = self.job("Switching ReShade build…", false, work).await;
            return self
                .undo_if_failed(result, |settings| settings.addon = before)
                .await;
        }
        Ok(ok(Some(self.state())))
    }

    /// A switch whose download failed (offline, busy) puts the setting back, so the panel shows what games use.
    async fn undo_if_failed(
        &self,
        mut result: Value,
        undo: impl FnOnce(&mut Settings),
    ) -> Result<Value, Error> {
        if result["ok"] != json!(true) {
            if let Err(e) = self.save_settings(undo).await {
                error!("settings not put back: {}", e.message());
            }
            result["state"] = self.state();
        }
        Ok(result)
    }

    pub async fn set_version(self: Rc<Self>, (version,): (String,)) -> Result<Value, Error> {
        if version != "latest" && !release::versions().contains(&version.as_str()) {
            return self.refused("That ReShade version is not offered.");
        }
        let before = self.settings.borrow().version.clone();
        if let Err(e) = self.save_settings(|s| s.version = version).await {
            return self.refused(e.message());
        }
        if self.installed().is_none() {
            return Ok(ok(Some(self.state())));
        }
        let work = Work::ApplyVersion;
        let result = self.job("Switching ReShade version…", false, work).await;
        self.undo_if_failed(result, |settings| settings.version = before)
            .await
    }

    pub async fn scan_games(self: Rc<Self>, (): ()) -> Result<Value, Error> {
        let root = self.paths.steam_root();
        let found = dk::blocking(move || Ok(games::all_games(&root))).await?;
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
                    vec![format!(
                        "games set up not checked against the library: {}",
                        e.message()
                    )]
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
        Ok(ok(Some(self.state())))
    }

    /// Load the RenoDX wiki's mod list again (also at startup, at most once a day). A failure keeps the old list,
    /// with the reason in state.renodx.error.
    pub async fn refresh_renodx(self: Rc<Self>, (): ()) -> Result<Value, Error> {
        match renodx::fetch_list(&self.cancel).await {
            Ok(mods) => {
                let installable = mods.iter().filter(|m| !m.files.is_empty()).count();
                info!(
                    "RenoDX list: {} mods, {installable} installable",
                    mods.len()
                );
                *self.renodx.borrow_mut() = RenodxList {
                    mods,
                    fetched_at: Some(now()),
                    error: String::new(),
                    format: Some(RENODX_FORMAT),
                };
            }
            Err(e) if e.is_refusal() => {
                warn!("RenoDX list: {}", e.message());
                self.renodx.borrow_mut().error = e.message().to_owned();
            }
            Err(e) => return Err(e),
        }
        if let Err(e) = self.renodx.borrow().save(&self.renodx_path()) {
            error!("RenoDX list not saved: {e}");
        }
        self.match_renodx();
        info!(
            "RenoDX: {} game(s) in the library have a mod",
            self.renodx_match.borrow().len()
        );
        Ok(ok(Some(self.state())))
    }

    /// Every mod that can be installed from here, for picking one by hand.
    pub async fn get_renodx_mods(self: Rc<Self>, (): ()) -> Result<Value, Error> {
        let renodx = self.renodx.borrow();
        let mut mods: Vec<&Mod> = renodx.mods.iter().collect();
        mods.retain(|m| !m.files.is_empty());
        mods.sort_by_cached_key(|m| m.name.to_lowercase());
        let view = |m: &Mod| json!({"name": m.name, "status": m.status});
        let mods: Vec<Value> = mods.into_iter().map(view).collect();
        Ok(json!({"ok": true, "mods": mods}))
    }

    pub async fn check_for_updates(self: Rc<Self>, (channel,): (Channel,)) -> Result<Value, Error> {
        Ok(self.updates.check_in(channel, true).await)
    }

    pub async fn perform_update(
        self: Rc<Self>,
        (version, channel): (String, Channel),
    ) -> Result<Value, Error> {
        Ok(self.updates.download_from(channel, &version).await)
    }

    /// Copying game files and hashing them, off the thread that answers the panel. The caller holds `lock`; the others
    /// read the list as it was until this ends. A panic keeps the list as the work left it: what was done until then is
    /// recorded there, and the file may be older (a failed save).
    async fn change<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Manifest) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let mut manifest = self.manifest.borrow().clone();
        #[cfg(all(test, unix))]
        let work = tests::trial::on_trial(work);
        let (manifest, result) = dk::blocking(move || {
            let result = dk::caught(|| work(&mut manifest));
            Ok((manifest, result))
        })
        .await?;
        *self.manifest.borrow_mut() = manifest;
        result
    }

    /// Downloads in flight are cancelled, background tasks stop and no job starts any more.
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

/// The ReShade build games use, and where the files for a game are.
struct Build {
    root: PathBuf,
    renodx_root: PathBuf,
    version: String,
    addon: bool,
}

impl Build {
    fn dll(&self, bits: u32) -> PathBuf {
        release::dll_path(&self.root, &self.version, self.addon, bits)
    }

    /// The files of one game, in the order they are written.
    fn sources(&self, api: &str, bits: u32, choices: &Choices) -> Result<install::Sources, Error> {
        if api.is_empty() || !matches!(bits, 32 | 64) {
            return Err(Error::refusal("its record is damaged"));
        }
        let mut files = vec![
            (format!("{api}.dll"), self.dll(bits)),
            (
                install::COMPILER.to_owned(),
                release::compiler_path(&self.root, bits),
            ),
        ];
        if choices.autohdr {
            let name = format!("AutoHDR.addon{bits}");
            files.push((name, release::autohdr_path(&self.root, bits)));
        }
        if let Some(file) = &choices.renodx_file {
            files.push((file.clone(), self.renodx_root.join(paths::path(file))));
        }
        Ok(files)
    }
}

/// Whether what was loaded or checked then is due again.
fn is_old(at: Option<f64>) -> bool {
    now() - at.unwrap_or(0.0) > CHECK_EVERY
}

fn spawn(plugin: &Rc<Reshade>, task: impl std::future::Future<Output = ()> + 'static) {
    let handle = tokio::task::spawn_local(task);
    plugin.tasks.borrow_mut().push(handle);
}

#[cfg(test)]
mod tests;
