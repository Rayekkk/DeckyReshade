// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! The logs the panel shows and the report for a bug report.

use super::*;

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

impl Reshade {
    /// The end of the plugin's log and, for a game, of its ReShade.log: beside ReShade when set up, else beside exe.
    pub async fn get_logs(&self, appid: &Value, exe: &Value) -> Result<Value, Error> {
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

    pub async fn report(&self) -> Result<PathBuf, Error> {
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
    pub async fn save_report(&self) -> Result<Value, Error> {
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
}
