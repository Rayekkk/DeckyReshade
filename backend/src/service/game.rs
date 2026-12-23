// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! The calls for one game: its page, turning ReShade on and off, and what its sessions showed.

use super::*;
use crate::games::Candidate;
use crate::install::{CLOSE_FOR_INI, EngineIni, IniValues, Setup};

/// What the panel asks for, after every check that needs no lock.
struct Wanted {
    game: Game,
    /// its folder, with links followed
    install_dir: String,
    exe: String,
    api: String,
    bits: u32,
    /// `renodx_file` is known only once the mod is downloaded
    choices: Choices,
    renodx: Option<Mod>,
}

/// A game's Engine.ini to change, and the prefix it is in.
struct GameIni {
    prefix: String,
    change: EngineIni,
}

/// The file `exe` names in the game's folder, links followed; None when it leads out of it.
pub fn inside(game: &Game, exe: &str) -> Option<String> {
    let install_dir = real(&game.install_dir);
    let file = real(&install::join(&install_dir, exe));
    file.starts_with(&format!("{install_dir}/")).then_some(file)
}

/// A path with its links followed.
fn real(path: &str) -> String {
    paths::text(&dk::fs::realpath(&install::absolute(paths::path(path))))
}

impl Reshade {
    pub fn game(&self, appid: u64) -> Option<Game> {
        let games = self.games.borrow();
        games.iter().find(|g| g.appid == appid).cloned()
    }

    fn entry(&self, appid: u64) -> Option<Entry> {
        self.manifest.borrow().entries.get(&appid).cloned()
    }

    /// What the panel shows for one game: executables, the chosen one, bitness, API, AutoHDR, the RenoDX mod and
    /// ReShade's log.
    pub async fn get_game(
        self: Rc<Self>,
        (appid, exe, renodx): (u64, String, String),
    ) -> Result<Value, Error> {
        let game = self.game(appid).ok_or_else(|| Error::refusal(NOT_FOUND))?;
        let walked = game.clone();
        let (mut candidates, anticheat) = dk::blocking(move || Ok(games::inspect(&walked))).await?;
        let entry = self.entry(appid);
        let wanted = match (exe.is_empty(), &entry) {
            (true, Some(entry)) => &entry.exe,
            _ => &exe,
        };
        let mut chosen = candidates.iter().find(|c| c.exe == *wanted).cloned();
        if chosen.is_none()
            && let Some(entry) = &entry
        {
            // set up for an executable no longer offered: still show it
            let shown = Candidate {
                exe: entry.exe.clone(),
                bits: entry.bits,
                running: false,
            };
            candidates.insert(0, shown.clone());
            chosen = Some(shown);
        }
        let Some(chosen) = chosen.or_else(|| candidates.first().cloned()) else {
            // lasting: the panel shows the reason without Try again (UI.md §4)
            let why = "No Windows executable found in this game's folder (a native Linux game?).";
            return Err(Error::refusal(why).with("unsupported", json!(true)));
        };
        let exe_path = install::join(&game.install_dir, &chosen.exe);
        let folder = install::dirname(&exe_path);
        let set_up_in = entry.as_ref().map_or(&folder, |e| &e.target_dir).clone();
        let there = install::of_folder(&self.manifest.borrow(), &set_up_in);
        let (build, set_up) = (self.build().dll(chosen.bits), entry.clone());
        let ((api, how), log, others) = dk::blocking(move || {
            Ok((
                games::detect_api(&paths::path(&exe_path)),
                diag::reshade_log(&folder),
                install::others(&set_up_in, set_up.as_ref(), &there, &build),
            ))
        })
        .await?;
        let auto = self.renodx_match.borrow().get(&appid).cloned();
        let auto_name = auto.as_ref().map_or("", |m| &m.name).to_owned();
        let installed = entry.as_ref().map_or("", |e| &e.choices.renodx);
        let list = self.renodx.borrow();
        let shown_mod = match (installed, renodx.as_str()) {
            ("", "") => auto.as_ref(),
            ("", picked) => list.find(picked).or(auto.as_ref()), // gone from the list since it was picked
            (installed, _) => list.find(installed),
        };
        let mut answer = json!({
            "ok": true,
            "candidates": candidates,
            "exe": chosen.exe,
            "bits": chosen.bits,
            "detected_api": api,
            "detected_how": how,
            "anticheat": anticheat,
            "enabled": entry.is_some(),
            "api": entry.as_ref().map(|e| &e.api),
            "autohdr": entry.as_ref().is_some_and(|e| e.choices.autohdr),
            "renodx": {"installed": installed, "auto": auto_name,
                       "mod": shown_mod.map(|m| mod_view(m, chosen.bits))},
            "log": log.view(),
        });
        if !others.is_empty() {
            answer["others"] = json!(others);
        }
        Ok(answer)
    }

    /// Set ReShade up for one game, with AutoHDR or a RenoDX mod (by its name in the list); when it already is with
    /// other choices, that is undone first. A RenoDX mod is downloaded again each time (snapshot builds). `replace`:
    /// another ReShade in the place of ours is set aside, and put back when the game is turned off.
    pub async fn enable_game(
        self: Rc<Self>,
        (appid, exe, api, autohdr, renodx, replace): (u64, String, String, bool, String, bool),
    ) -> Result<Value, Error> {
        // not the whole entry: a counted session or a followed move is no other choice
        let choice = |plugin: &Self| plugin.entry(appid).map(|e| (e.exe, e.api, e.choices));
        let before = choice(&self);
        let mut wanted = self.check_choices(appid, exe, api, autohdr, renodx).await?;
        let prefix = self.wine_prefix_for(&wanted)?;
        let ini = self.engine_ini_for(&wanted, &prefix)?;
        info!(
            "enable {appid} '{}': {} {}-bit api={} autohdr={autohdr} renodx={:?} prefix={prefix:?} engine_ini={:?}",
            wanted.game.name,
            paths::shown(&wanted.exe),
            wanted.bits,
            wanted.api,
            wanted.choices.renodx,
            ini.as_ref().map(|ini| &ini.change.path)
        );
        // before the lock: a download must not hold up other games, the report or session checks
        self.download_renodx(&mut wanted).await?;
        let _lock = self.lock.lock().await;
        self.check_again(&wanted, ini.as_ref())?;
        if choice(&self) != before {
            return Err(Error::refusal(
                "ReShade was turned on, off or changed in this game meanwhile, so this change was not made. Try again \
                 if you still want it.",
            ));
        }
        if autohdr {
            self.ensure_autohdr().await?;
        }
        self.set_up(wanted, prefix, ini, replace).await?;
        let wine = self.entry(appid).and_then(|e| e.wine);
        info!("enable {appid} done, wine setting: {wine:?}");
        Ok(ok(None))
    }

    /// Refuses what cannot work, in the order the panel's user can do something about it.
    async fn check_choices(
        &self,
        appid: u64,
        exe: String,
        api: String,
        autohdr: bool,
        renodx: String,
    ) -> Result<Wanted, Error> {
        let refuse = |why: &str| Err(Error::refusal(why));
        let Some(game) = self.game(appid) else {
            return refuse(NOT_FOUND);
        };
        if !games::APIS.contains(&api.as_str()) {
            return refuse("Pick the graphics API by hand: Vulkan games are not supported yet.");
        }
        let problem = self.manifest.borrow().problem.clone();
        if !problem.is_empty() {
            return refuse(&problem);
        }
        if self.installed().is_none() {
            return refuse("Set up ReShade first.");
        }
        let addon = self.addon_installed();
        if autohdr && !(addon && games::DXGI_APIS.contains(&api.as_str())) {
            return refuse("AutoHDR needs the add-on build and a DirectX 10/11/12 game.");
        }
        let mut wanted_mod = None;
        if !renodx.is_empty() {
            wanted_mod = self.renodx.borrow().find(&renodx).cloned();
            if wanted_mod.is_none() {
                return refuse(
                    "That RenoDX mod is no longer in the list; refresh it (ReShade version page).",
                );
            }
            if !addon {
                return refuse("RenoDX needs the add-on build (ReShade version page).");
            }
            if autohdr {
                return refuse("Use RenoDX or AutoHDR, not both: together they tone-map twice.");
            }
        }
        let file = inside(&game, &exe).map(|file| paths::path(&file));
        let Some(file) = file.filter(|file| file.is_file()) else {
            return refuse(install::EXE_GONE);
        };
        let info = dk::blocking(move || Ok(games::pe_info(&file))).await?;
        let Some(info) = info else {
            return refuse("That file is not a Windows executable.");
        };
        Ok(Wanted {
            install_dir: real(&game.install_dir),
            game,
            exe,
            api,
            bits: info.bits,
            choices: Choices {
                autohdr,
                renodx,
                renodx_file: None,
            },
            renodx: wanted_mod,
        })
    }

    /// The prefix for the Wine setting of an API that needs one; "" for the others.
    fn wine_prefix_for(&self, wanted: &Wanted) -> Result<String, Error> {
        if !install::WINE_APIS.contains(&wanted.api.as_str())
            || self.settings.borrow().use_launch_options
        {
            return Ok(String::new());
        }
        let prefix = install::wine_prefix(&wanted.game, &self.paths.steam_root());
        match prefix.is_empty() {
            true => Err(Error::refusal(
                "Start the game once first, so Proton makes its Wine prefix; then turn ReShade on.",
            )),
            false => Ok(prefix),
        }
    }

    /// For an Unreal Engine game whose RenoDX mod wants HDR on in its Engine.ini.
    fn engine_ini_for(&self, wanted: &Wanted, prefix: &str) -> Result<Option<GameIni>, Error> {
        let values = wanted.renodx.as_ref().map(|m| m.engine_ini.clone());
        let Some(values) = values.filter(|values| !values.is_empty()) else {
            return Ok(None);
        };
        let prefix = match prefix {
            "" => install::wine_prefix(&wanted.game, &self.paths.steam_root()),
            prefix => prefix.to_owned(),
        };
        let project = install::unreal_project(&wanted.install_dir, &wanted.exe);
        if project.is_empty() {
            return Err(Error::refusal(
                "This game's Unreal Engine folders are not where DeckyReshade looks for them; add the \
                 Engine.ini lines from the RenoDX list by hand.",
            ));
        }
        let path = match prefix.is_empty() {
            true => String::new(),
            false => install::engine_ini_path(&prefix, &project),
        };
        if path.is_empty() {
            return Err(Error::refusal(
                "Start the game once first, so it makes its settings folder; then turn the RenoDX mod on.",
            ));
        }
        if install::prefix_in_use(&prefix) {
            return Err(Error::refusal(CLOSE_FOR_INI));
        }
        let change = EngineIni { path, values };
        Ok(Some(GameIni { prefix, change }))
    }

    async fn download_renodx(&self, wanted: &mut Wanted) -> Result<(), Error> {
        let Some(found) = &wanted.renodx else {
            return Ok(());
        };
        let link = found.file(wanted.bits).map_or("none", String::as_str);
        info!("RenoDX: downloading {link}");
        let file = renodx::download(found, wanted.bits, &self.renodx_root(), &self.cancel).await?;
        let name = file.file_name().map(|name| paths::text(Path::new(name)));
        wanted.choices.renodx_file = name;
        Ok(())
    }

    /// What may have changed while the mod was downloaded.
    fn check_again(&self, wanted: &Wanted, ini: Option<&GameIni>) -> Result<(), Error> {
        if self.installed().is_none() {
            return Err(Error::refusal("Set up ReShade first."));
        }
        if (wanted.choices.autohdr || wanted.renodx.is_some()) && !self.addon_installed() {
            return Err(Error::refusal(
                "AutoHDR and RenoDX need the add-on build (ReShade version page).",
            ));
        }
        if ini.is_some_and(|ini| install::prefix_in_use(&ini.prefix)) {
            return Err(Error::refusal(CLOSE_FOR_INI));
        }
        Ok(())
    }

    /// The work on the game's files.
    async fn set_up(
        &self,
        wanted: Wanted,
        prefix: String,
        ini: Option<GameIni>,
        replace: bool,
    ) -> Result<(), Error> {
        let before = self.entry(wanted.game.appid);
        // a renamed RenoDX snapshot counts as a change too, or the old add-on would stay beside the new one
        let same =
            |e: &Entry| e.exe == wanted.exe && e.api == wanted.api && e.choices == wanted.choices;
        let again = before.as_ref().is_some_and(|e| !same(e));
        // replaced once: not asked again when its tool has put the same file back since
        let target = install::dirname(&install::join(&wanted.game.install_dir, &wanted.exe));
        let replaced = before.as_ref().is_some_and(|e| {
            let aside = e.backups.get(&format!("{}.dll", wanted.api));
            e.target_dir == target && aside.is_some()
        });
        let build = self.build();
        let sources = build.sources(&wanted.api, wanted.bits, &wanted.choices)?;
        let dll = build.dll(wanted.bits);
        let shaders_dir = paths::text(&self.shaders_root());
        self.change(move |m| {
            let setup = Setup {
                game: &wanted.game,
                exe: &wanted.exe,
                api: &wanted.api,
                bits: wanted.bits,
                sources,
                shaders_dir: &shaders_dir,
                prefix: &prefix,
                preset: wanted.choices.autohdr.then(install::autohdr_preset),
                settings: wanted.renodx.map_or(IniValues::new(), |m| m.settings),
                engine_ini: ini.map(|ini| ini.change),
                replace: replace || replaced,
                choices: wanted.choices,
            };
            match again {
                true => install::set_up_again(m, &setup, &dll),
                false => install::enable(m, &setup),
            }
        })
        .await
    }

    pub async fn disable_game(self: Rc<Self>, (appid,): (u64,)) -> Result<Value, Error> {
        let problem = self.manifest.borrow().problem.clone();
        if !problem.is_empty() {
            return Err(Error::refusal(problem)); // what was put where is unknown: nothing is removed blindly
        }
        if self
            .entry(appid)
            .is_some_and(|e| !paths::path(&e.target_dir).is_dir())
        {
            self.clone().scan_games(()).await?; // moved since the last scan: our files went along
        }
        let _lock = self.lock.lock().await;
        let kept = self.change(move |m| install::disable(m, appid)).await?;
        info!("disable {appid}: kept={kept:?}");
        Ok(json!({"ok": true, "kept": kept}))
    }

    pub async fn session_started(self: Rc<Self>, (appid,): (u64,)) -> Result<Value, Error> {
        let managed = self.manifest.borrow().entries.contains_key(&appid);
        if managed {
            self.sessions.borrow_mut().insert(appid, now());
            info!("session started: {appid}");
        }
        Ok(json!({"ok": true, "managed": managed}))
    }

    /// Whether ReShade ran in the session that just ended: its log in the game folder is the proof. One session
    /// without it is often a launcher closed early; twice in a row is worth a warning.
    pub async fn session_ended(self: Rc<Self>, (appid,): (u64,)) -> Result<Value, Error> {
        let started = self.sessions.borrow_mut().remove(&appid);
        let entry = self.entry(appid);
        let (Some(entry), Some(started)) = (&entry, started) else {
            return Ok(json!({"ok": true, "managed": entry.is_some()}));
        };
        let target = entry.target_dir.clone();
        let (loaded, log) = dk::blocking(move || {
            let loaded = install::loaded_since(&target, started);
            Ok((loaded, diag::reshade_log(&target)))
        })
        .await?;
        let errors = &log.errors;
        info!("session ended: {appid} loaded={loaded} log errors={errors:?}");
        // AutoHDR that left the game in SDR is said once per game, not after every session
        let hdr_failed = loaded
            && entry.choices.autohdr
            && matches!(log.autohdr, "off" | "no_hdr")
            && !entry.autohdr_warned;
        let missed = match loaded {
            true => 0,
            false => entry.missed.unwrap_or(0).saturating_add(1),
        };
        self.count_session(appid, missed, hdr_failed).await;
        let warning = if hdr_failed {
            warn!("AutoHDR in {appid}: {}", log.autohdr);
            hdr_warning(&entry.name, log.autohdr)
        } else if !loaded && missed >= 2 {
            let exe = paths::shown(&entry.exe);
            warn!("ReShade did not load in {appid} twice: {exe} {}", entry.api);
            missed_warning(&entry.name, self.settings.borrow().use_launch_options)
        } else {
            return Ok(json!({"ok": true, "managed": true, "loaded": loaded}));
        };
        Ok(json!({"ok": true, "managed": true, "loaded": loaded, "warning": warning}))
    }

    async fn count_session(&self, appid: u64, missed: u64, hdr_warned: bool) {
        let _lock = self.lock.lock().await;
        let mut manifest = self.manifest.borrow_mut();
        if let Some(entry) = manifest.entries.get_mut(&appid) {
            entry.missed = Some(missed);
            entry.autohdr_warned |= hdr_warned;
        }
        if let Err(e) = manifest.save() {
            // only a counter: the answer matters more
            warn!("session ended: {appid}: not saved: {}", e.message());
        }
    }
}

/// A mod for the panel: the bitnesses it has files for instead of their addresses, and where the chosen one is from.
fn mod_view(found: &Mod, bits: u32) -> Value {
    let mut names: Vec<&String> = found.files.keys().collect();
    names.sort();
    let mut view = json!(found);
    view["files"] = json!(names);
    view["host"] = json!(renodx::host(found.file(bits)));
    view
}

fn hdr_warning(name: &str, autohdr: &str) -> String {
    match autohdr {
        "no_hdr" => format!(
            "{name} ran without HDR: HDR is off in Steam's display settings, or this screen has no HDR."
        ),
        _ => format!(
            "AutoHDR could not switch {name} to HDR: the add-on does not work with every game. Turn AutoHDR \
             off for it, or use a RenoDX mod if the game has one."
        ),
    }
}

fn missed_warning(name: &str, use_launch_options: bool) -> String {
    let how = match use_launch_options {
        true => "or check that its launch options still have the line DeckyReshade gives",
        false => {
            "or turn on \"Use launch options\" (ReShade version page) and paste the line it gives into the game's \
             launch options"
        }
    };
    format!(
        "ReShade did not start in {name} twice in a row. Pick another executable or graphics API for it in \
         DeckyReshade, {how}."
    )
}

#[cfg(all(test, unix))]
mod tests;
