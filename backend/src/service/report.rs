// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! The logs the panel shows and the report for a bug report.

use super::*;

/// Seconds east of UTC, from `date +%z`.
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
    pub async fn get_logs(self: Rc<Self>, (appid, exe): (u64, String)) -> Result<Value, Error> {
        let set_up = self.manifest.borrow().entries.get(&appid).cloned();
        let folder = match (set_up, self.game(appid)) {
            (Some(entry), _) => Some(entry.target_dir),
            (None, Some(game)) if !exe.is_empty() => {
                let file = inside(&game, &exe);
                file.map(|file| install::dirname(&file))
            }
            _ => None,
        };
        let (plugin, reshade) = dk::blocking(move || {
            let log = folder.map(|folder| paths::path(&folder).join(install::LOG));
            Ok((
                diag::tail(&diag::plugin_log_path(), 300),
                log.map_or(String::new(), |log| diag::tail(&log, 200)),
            ))
        })
        .await?;
        Ok(json!({"ok": true, "plugin": plugin, "reshade": reshade}))
    }

    async fn report(&self) -> Result<PathBuf, Error> {
        let header = {
            let release = self.release.borrow();
            let packages = shaders::installed(&self.shaders_root());
            let or_none = |text: Option<String>| text.unwrap_or_else(|| "None".into());
            let ready = self.autohdr_ready(&packages);
            [
                ("Plugin", self.version.clone()),
                ("System", diag::os_release(Path::new("/etc/os-release"))),
                ("Settings", diag::shown(&self.settings.borrow().view())),
                (
                    "ReShade",
                    format!(
                        "{} addon={} latest={} check_error={}",
                        or_none(self.installed()),
                        diag::shown(&json!(release.addon)),
                        or_none(release.latest.clone()),
                        diag::quoted(release.check_error.as_deref().unwrap_or(""))
                    ),
                ),
                ("AutoHDR files", diag::shown(&json!(ready))),
                (
                    "Shader packages",
                    match packages.is_empty() {
                        true => "none".into(),
                        false => packages.join(", "),
                    },
                ),
                ("Library", format!("{} games", self.games.borrow().len())),
            ]
        };
        let entries = self.manifest.borrow().entries.clone();
        let home = self.paths.home.clone();
        dk::blocking(move || {
            let games: Vec<diag::GameReport> = entries.iter().map(of_game).collect();
            let (stamp, now) = local_stamps();
            let plugin_log = diag::tail(&diag::plugin_log_path(), 400);
            let text = diag::report(&now, &header, &games, &plugin_log);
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
    pub async fn save_report(self: Rc<Self>, (): ()) -> Result<Value, Error> {
        let saved = {
            let _lock = self.lock.lock().await; // the manifest is not read while a game is being changed
            self.report().await
        };
        match saved {
            Ok(path) => {
                info!("report saved to Downloads");
                Ok(json!({"ok": true, "path": path.to_string_lossy()}))
            }
            Err(e) if e.is_os() => {
                error!("report failed: {e}");
                let why = format!("The report could not be saved ({}).", e.shown());
                Err(Error::refusal(why))
            }
            Err(e) => Err(e),
        }
    }
}

/// What a report says about one game set up.
fn of_game((appid, entry): (&u64, &Entry)) -> diag::GameReport<'static> {
    let mut files: Vec<&String> = entry.files.keys().collect();
    files.sort();
    let wine = entry.wine.as_ref();
    let wine = wine.map(|w| json!({"prefix": w.prefix, "exe": w.exe, "dll": w.dll}));
    let shown = paths::shown;
    let files: Vec<String> = files.into_iter().map(|name| shown(name)).collect();
    let details = vec![
        ("appid", json!(appid)),
        ("folder", json!(shown(&entry.target_dir))),
        ("exe", json!(shown(&entry.exe))),
        ("bits", json!(entry.bits)),
        ("api", json!(entry.api)),
        ("autohdr", json!(entry.choices.autohdr)),
        ("renodx", json!(entry.choices.renodx)),
        ("files", json!(files)),
        ("wine setting", json!(wine)),
        ("missed sessions", json!(entry.missed.unwrap_or(0))),
        ("log", diag::reshade_log(&entry.target_dir).view()),
    ];
    let log = paths::path(&entry.target_dir).join(install::LOG);
    (entry.name.clone(), details, diag::tail(&log, 80))
}
