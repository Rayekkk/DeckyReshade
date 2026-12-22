// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! The calls for one game: its page, turning ReShade on and off, and what its sessions showed.

use super::*;

impl Reshade {
    pub fn game(&self, appid: &Value) -> Option<Game> {
        let key = values::key(appid).ok().flatten()?; // `==`, not a dict lookup: a list matches nothing
        self.games
            .borrow()
            .iter()
            .find(|g| g.appid.to_string() == key)
            .cloned()
    }

    /// What the panel shows for one game: executables, the chosen one, bitness, API, AutoHDR, the RenoDX mod and
    /// ReShade's log.
    pub async fn get_game(
        &self,
        appid: &Value,
        exe: &Value,
        renodx: &Value,
    ) -> Result<Value, Error> {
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
    pub async fn enable_game(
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

    pub async fn disable_game(&self, appid: &Value) -> Result<Value, Error> {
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

    pub fn session_started(&self, appid: &Value) -> Result<Value, Error> {
        let key = self.manifest.borrow().key(appid)?;
        if let Some(key) = &key {
            self.sessions.borrow_mut().insert(key.clone(), now());
            info!("session started: {}", values::str_of(appid));
        }
        Ok(with(ok(None), &pairs([("managed", json!(key.is_some()))])))
    }

    /// Whether ReShade ran in the session that just ended: its log in the game folder is the proof. One session
    /// without it is often a launcher closed early; twice in a row is worth a warning.
    pub async fn session_ended(&self, appid: &Value) -> Result<Value, Error> {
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
}

/// `{name: file}` of one game's ReShade build (Python's `_sources`).
pub fn sources(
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
pub fn real(path: &str) -> String {
    let path = std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path));
    dk::fs::realpath(&path).to_string_lossy().into_owned()
}

/// `entry.get("missed", 0) + 1`.
pub fn plus_one(missed: Option<&Value>) -> Result<Value, Error> {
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
