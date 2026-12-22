// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! Jobs: one download at a time, which the panel follows; errors are kept for it.

use super::*;

/// What a job does.
pub enum Work {
    SwitchBuild(String, bool),
    ApplyVersion,
    Setup(bool),
    Update,
    LoadPackages,
    InstallPackage(Package),
    RemovePackage(String),
    UpdateShaders,
    RemoveData,
}

impl Reshade {
    /// Run work as the one job the panel follows (state.job). A failure is answered and also kept in state.job.error
    /// (not when quiet: the startup auto-update).
    pub async fn job(self: &Rc<Self>, label: &str, quiet: bool, work: Work) -> Value {
        if self.stopping.get() {
            return fail("DeckyReshade is stopping.", Some(self.state()));
        }
        let running = self.job.borrow().task.clone();
        if !running.is_empty() {
            let wait = format!("Wait for “{running}” to finish.");
            return fail(wait, Some(self.state()));
        }
        *self.job.borrow_mut() = Job {
            task: label.to_owned(),
            error: String::new(),
        };
        self.note.take();
        info!("job started: {label}");
        // in a task of its own: any failure, a panic too, must end the job, or the panel would wait for it forever
        let plugin = self.clone();
        let task = tokio::task::spawn_local(async move {
            let _lock = plugin.lock.lock().await;
            plugin.run(work).await
        });
        let result = task.await.unwrap_or_else(|_| Err(dk::panicked()));
        let mut job = Job::default();
        let failed = match result {
            Ok(()) => {
                job.error = self.note.take();
                info!("job done: {label}");
                None
            }
            Err(e) => {
                log_failure(&format!("job failed: {label}"), &e);
                let message = message(&e).to_owned();
                if !quiet {
                    job.error = message.clone();
                }
                Some(message)
            }
        };
        *self.job.borrow_mut() = job;
        match failed {
            None => ok(Some(self.state())),
            Some(message) => fail(message, Some(self.state())),
        }
    }

    pub async fn run(&self, work: Work) -> Result<(), Error> {
        match work {
            Work::SwitchBuild(version, addon) => self.switch_build(&version, addon).await,
            Work::ApplyVersion => self.apply_version().await,
            Work::Setup(autohdr) => {
                self.apply_version().await?;
                if shaders::installed(&self.shaders_root()).is_empty() {
                    for package in self.ensure_packages().await? {
                        if package.default || package.required {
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
                    if shaders::installed(&self.shaders_root()).contains(&package.id) {
                        shaders::install(&self.shaders_root(), &package, &self.cancel).await?;
                    }
                }
                Ok(())
            }
            Work::RemoveData => self.remove_data_now().await,
        }
    }

    /// Fetch one ReShade build, move every game to it, keep only it on disk.
    pub async fn switch_build(&self, version: &str, addon: bool) -> Result<(), Error> {
        let root = self.reshade_root();
        release::fetch(&root, version, addon, &self.cancel).await?;
        release::fetch_compilers(&root, &self.cancel).await?;
        let build = Build {
            version: version.to_owned(),
            addon,
            ..self.build()
        };
        let done = self
            .change(move |m| {
                let sources = |e: &Entry| build.sources(&e.api, e.bits, &e.choices);
                Ok(install::refresh(m, sources))
            })
            .await?;
        {
            let mut release = self.release.borrow_mut();
            release.version = Some(version.to_owned());
            release.addon = Some(addon);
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

    /// Ask reshade.me for its version. That it cannot be told is remembered for the panel.
    async fn check(&self) -> Result<(), Error> {
        let latest = release::latest_version(&self.cancel).await;
        {
            let mut release = self.release.borrow_mut();
            match latest {
                Ok(latest) => {
                    info!("version check: reshade.me offers {latest}");
                    release.latest = Some(latest);
                    release.check_error = Some(String::new());
                }
                Err(e) if e.is_refusal() => {
                    warn!("version check: {}", e.message());
                    release.check_error = Some(e.message().to_owned());
                }
                Err(e) => return Err(e),
            }
            release.checked_at = Some(now());
        }
        self.save_release()
    }

    pub async fn check_reshade(self: Rc<Self>, (): ()) -> Result<Value, Error> {
        self.check().await?;
        Ok(ok(Some(self.state())))
    }

    pub async fn target_version(&self) -> Result<String, Error> {
        let version = self.settings.borrow().version.clone();
        if version != "latest" {
            return Ok(version);
        }
        self.check().await?; // only tells the panel about a newer release; installed is always a version with known sums
        Ok(release::fallback().to_owned())
    }

    pub async fn apply_version(&self) -> Result<(), Error> {
        let version = self.target_version().await?;
        let addon = self.settings.borrow().addon;
        self.switch_build(&version, addon).await
    }

    pub async fn ensure_packages(&self) -> Result<Vec<Package>, Error> {
        if let Some(packages) = self.packages.borrow().clone() {
            return Ok(packages);
        }
        let packages = shaders::fetch_list(&self.cancel).await?;
        *self.packages.borrow_mut() = Some(packages.clone());
        Ok(packages)
    }

    /// The AutoHDR add-on and the AdvancedAutoHDR effect, downloaded the first time a game uses them.
    pub async fn ensure_autohdr(&self) -> Result<(), Error> {
        release::fetch_autohdr(&self.reshade_root(), &self.cancel).await?;
        if !shaders::installed(&self.shaders_root())
            .iter()
            .any(|p| p == AUTOHDR_PACKAGE)
        {
            let packages = self.ensure_packages().await?;
            let Some(package) = packages.iter().find(|p| p.id == AUTOHDR_PACKAGE) else {
                return Err(Error::refusal(
                    "ReShade's package list no longer has AdvancedAutoHDR.",
                ));
            };
            shaders::install(&self.shaders_root(), package, &self.cancel).await?;
        }
        Ok(())
    }

    /// Move every game to the newest version with known sums; reshade.me is asked only so the panel can tell about a
    /// release that is not installable yet.
    pub async fn update(&self) -> Result<(), Error> {
        if self.settings.borrow().version != "latest" {
            return Ok(());
        }
        self.check().await?;
        let known = release::fallback();
        if newer(Some(known), self.installed().as_deref()) {
            self.switch_build(known, self.addon_installed()).await?;
        }
        Ok(())
    }

    // ---- the panel's calls ---------------------------------------------------------------------------------------

    pub async fn update_reshade(self: Rc<Self>, (quiet,): (bool,)) -> Result<Value, Error> {
        let label = "Checking for a new ReShade…";
        Ok(self.job(label, quiet, Work::Update).await)
    }

    pub async fn load_packages(self: Rc<Self>, (): ()) -> Result<Value, Error> {
        let label = "Loading the shader package list…";
        Ok(self.job(label, false, Work::LoadPackages).await)
    }

    pub async fn update_shaders(self: Rc<Self>, (): ()) -> Result<Value, Error> {
        let label = "Updating shaders…";
        Ok(self.job(label, false, Work::UpdateShaders).await)
    }

    pub async fn remove_data(self: Rc<Self>, (): ()) -> Result<Value, Error> {
        let label = "Removing downloaded files…";
        Ok(self.job(label, false, Work::RemoveData).await)
    }

    pub async fn setup(
        self: Rc<Self>,
        (addon, version, autohdr): (bool, String, bool),
    ) -> Result<Value, Error> {
        let offered = release::versions().contains(&version.as_str());
        let version = if offered { &version } else { "latest" };
        let saved = self.save_settings(|settings| {
            settings.addon = addon;
            settings.version = version.to_owned();
        });
        if let Err(e) = saved.await {
            return self.refused(e.message());
        }
        info!("setup: addon={addon} version={version} autohdr={autohdr}");
        let work = Work::Setup(autohdr && addon);
        Ok(self.job("Downloading ReShade…", false, work).await)
    }

    pub async fn set_package(self: Rc<Self>, (pid, on): (String, bool)) -> Result<Value, Error> {
        let find = |packages: &Option<Vec<Package>>| {
            let mut all = packages.iter().flatten();
            all.find(|p| p.id == pid).cloned()
        };
        let Some(package) = find(&self.packages.borrow()) else {
            return self.refused("That shader package is not in the list any more.");
        };
        let (label, work) = match on {
            true => (
                format!("Downloading {}…", package.name),
                Work::InstallPackage(package),
            ),
            false => (
                format!("Removing {}…", package.name),
                Work::RemovePackage(pid),
            ),
        };
        Ok(self.job(&label, false, work).await)
    }

    pub async fn remove_data_now(&self) -> Result<(), Error> {
        {
            let manifest = self.manifest.borrow();
            if !manifest.problem.is_empty() {
                // which games still use the files is unknown: their ReShade.ini point at them
                return Err(Error::refusal(manifest.problem.clone()));
            }
            if !manifest.unread.is_empty() {
                return Err(Error::refusal(
                    "Part of the list of games set up is damaged; a game may still use these files.",
                ));
            }
            if !manifest.entries.is_empty() {
                return Err(Error::refusal(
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
        *self.release.borrow_mut() = Release::default();
        self.save_release()?;
        *self.packages.borrow_mut() = None;
        Ok(())
    }
}

/// What the panel says after a switch that did not reach every game; empty when it did.
pub fn switch_note(version: &str, done: &install::Refreshed) -> String {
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
