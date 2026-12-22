// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! Jobs: one download at a time, which the panel follows; errors are kept for it.

use super::*;

/// A long download as the one job the panel follows (`_job`'s work).
pub enum Work {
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

impl Reshade {
    /// Run work as the one job the panel follows (state.job). A failure is answered and also kept in state.job.error
    /// (not when quiet: the startup auto-update).
    pub async fn job(&self, label: &str, quiet: bool, work: Work) -> Result<Value, Error> {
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

    pub async fn run(&self, work: Work) -> Result<(), Error> {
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
    pub async fn switch_build(&self, version: &str, addon: bool) -> Result<(), Error> {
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
    pub async fn check(&self) -> Result<Option<String>, Error> {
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

    pub async fn target_version(&self) -> Result<String, Error> {
        let version = self.setting("version");
        if version != "latest" {
            return Ok(version.as_str().unwrap_or("").to_owned());
        }
        self.check().await?; // only tells the panel about a newer release; installed is always a version with known sums
        Ok(release::fallback().to_owned())
    }

    pub async fn apply_version(&self) -> Result<(), Error> {
        let version = self.target_version().await?;
        let addon = values::truthy(&self.setting("addon"));
        self.switch_build(&version, addon).await
    }

    pub async fn ensure_packages(&self) -> Result<Vec<Value>, Error> {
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
    pub async fn update(&self) -> Result<(), Error> {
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

    pub async fn setup(
        &self,
        addon: &Value,
        version: &Value,
        autohdr: &Value,
    ) -> Result<Value, Error> {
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

    pub async fn set_package(&self, pid: &Value, on: &Value) -> Result<Value, Error> {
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

    pub async fn remove_data_now(&self) -> Result<(), Error> {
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
