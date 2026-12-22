// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! What the panel shows when something does not work: ReShade's own log per game, the plugin's log, and a report.
//!
//! ReShade writes ReShade.log next to its DLL on every start ("| ERROR |" lines name failed effects, a missing
//! compiler, an unsupported API). Its absence after a session means ReShade never loaded, which is a wrong
//! executable, API or Wine setting rather than a ReShade problem.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::install::{LOG, mtime};
use crate::paths::path;

const MAX_READ: u64 = 2 << 20;
static VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"ReShade version '(\d+\.\d+\.\d+)").unwrap());
/// the AutoHDR add-on put the swap chain in scRGB or HDR10 (DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709 is SDR)
static AUTOHDR_ON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"DXGI swapchain colour space DXGI_COLOR_SPACE_RGB_FULL_(G10_NONE_P709|G2084_NONE_P2020) set").unwrap()
});

/// The last lines of a text file, "" when it cannot be read.
pub fn tail(path: &Path, lines: usize) -> String {
    let read = || -> std::io::Result<Vec<u8>> {
        let mut f = std::fs::File::open(path)?;
        let size = f.seek(SeekFrom::End(0))?;
        f.seek(SeekFrom::Start(size.saturating_sub(256 << 10)))?;
        let mut data = vec![];
        f.read_to_end(&mut data)?;
        Ok(data)
    };
    let Ok(data) = read() else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&data);
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Summary of a game's ReShade.log.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReshadeLog {
    /// epoch s; None: there is no log
    pub modified: Option<f64>,
    pub version: String,
    /// the last few
    pub errors: Vec<String>,
    pub warnings: u64,
    /// "on", "off", "no_hdr", or "" when the add-on said nothing
    pub autohdr: &'static str,
}

impl ReshadeLog {
    pub fn view(&self) -> Value {
        let modified = self.modified.map_or(json!(0), |at| json!(at));
        json!({"found": self.modified.is_some(), "modified": modified, "version": self.version,
               "errors": self.errors, "warnings": self.warnings, "autohdr": self.autohdr})
    }
}

/// The version is on the first line; errors and warnings come from the last MAX_READ bytes.
pub fn reshade_log(folder: &str) -> ReshadeLog {
    let path = path(folder).join(LOG);
    let read = || -> std::io::Result<(f64, String, Vec<u8>, u64)> {
        let modified = mtime(&path).ok_or_else(|| std::io::Error::other("no file"))?;
        let mut f = std::fs::File::open(&path)?;
        let mut first = vec![];
        (&mut f).take(4096).read_to_end(&mut first)?;
        let size = f.seek(SeekFrom::End(0))?;
        f.seek(SeekFrom::Start(size.saturating_sub(MAX_READ)))?;
        let mut last = vec![];
        f.read_to_end(&mut last)?;
        Ok((
            modified,
            String::from_utf8_lossy(&first).into_owned(),
            last,
            size,
        ))
    };
    let Ok((modified, first, mut last, size)) = read() else {
        return ReshadeLog::default();
    };
    if size > MAX_READ {
        // the first line read is cut in half
        if let Some(at) = last.iter().position(|b| *b == b'\n') {
            last.drain(..=at);
        }
    }
    let version = VERSION.captures(&first).map(|m| m[1].to_owned());
    let (mut errors, mut warnings, mut autohdr): (Vec<String>, u64, &str) = (vec![], 0, "");
    let text = String::from_utf8_lossy(&last);
    for line in text.lines() {
        let parts: Vec<&str> = line.splitn(3, '|').map(str::trim).collect();
        if parts.len() < 3 {
            continue;
        }
        let (level, message) = (parts[1], parts[2]);
        if message.starts_with("[AutoHDR]") && autohdr != "on" {
            if AUTOHDR_ON.is_match(message) {
                autohdr = "on";
            } else if message.contains("no HDR support") {
                autohdr = "no_hdr";
            } else if autohdr.is_empty() {
                autohdr = "off";
            }
        }
        if level == "ERROR" && !errors.iter().any(|e| e == message) {
            errors.push(message.to_owned());
        } else if level == "WARN" {
            warnings += 1;
        }
    }
    errors.drain(..errors.len().saturating_sub(5));
    ReshadeLog {
        modified: Some(modified),
        version: version.unwrap_or_default(),
        errors,
        warnings,
        autohdr,
    }
}

/// The plugin's own log file: the one Decky Loader opened (through the shim), else the newest in the log folder.
pub fn plugin_log_path() -> PathBuf {
    for name in ["DRL_PLUGIN_LOG", "DECKY_PLUGIN_LOG"] {
        if let Some(path) = std::env::var_os(name).map(PathBuf::from)
            && path.is_file()
        {
            return path;
        }
    }
    let Ok(list) = std::fs::read_dir(dk::plugin::log_dir().unwrap_or_default()) else {
        return PathBuf::new();
    };
    let mut newest: Option<(f64, PathBuf)> = None;
    for entry in list.flatten() {
        if !entry.file_name().to_string_lossy().ends_with(".log") {
            continue;
        }
        let path = entry.path();
        let when = mtime(&path).unwrap_or(f64::MIN);
        if newest.as_ref().is_none_or(|(n, _)| when > *n) {
            newest = Some((when, path));
        }
    }
    newest.map(|(_, p)| p).unwrap_or_default()
}

pub fn os_release(path: &Path) -> String {
    let Ok(data) = std::fs::read(path) else {
        return "unknown".into();
    };
    let text = String::from_utf8_lossy(&data);
    let values: HashMap<&str, &str> = text
        .lines()
        .filter_map(|line| line.trim().split_once('='))
        .collect();
    let parts = ["NAME", "VERSION_ID", "BUILD_ID"]
        .map(|key| values.get(key).unwrap_or(&"").trim_matches('"'));
    match parts.join(" ").trim() {
        "" => "unknown".into(),
        text => text.to_owned(),
    }
}

/// A value as reports have always shown it: True, None, ['a', 'b'], {'key': 1.5}; a text alone is without quotes.
pub fn shown(value: &Value) -> String {
    let inside = |value: &Value| match value {
        Value::String(text) => quoted(text),
        other => shown(other),
    };
    match value {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(inside).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(map) => {
            let items = map
                .iter()
                .map(|(k, v)| format!("{}: {}", quoted(k), inside(v)));
            format!("{{{}}}", items.collect::<Vec<_>>().join(", "))
        }
    }
}

/// In single quotes, or in double ones when it holds a single quote only.
pub fn quoted(text: &str) -> String {
    let text = text.replace('\\', "\\\\").replace('\t', "\\t");
    match (text.contains('\''), text.contains('"')) {
        (true, false) => format!("\"{text}\""),
        _ => format!("'{}'", text.replace('\'', "\\'")),
    }
}

/// One game of a report: its title, its details, the end of its ReShade.log.
pub type GameReport<'a> = (String, Vec<(&'a str, Value)>, String);

/// A plain-text report to attach to a bug report. header: [(label, value)]; games: [(title, [(key, value)],
/// ReShade.log tail)]; plugin_log: its tail; now: the local time as 2026-01-31 12:00:00.
pub fn report(
    now: &str,
    header: &[(&str, String)],
    games: &[GameReport],
    plugin_log: &str,
) -> String {
    let mut out = vec![format!("DeckyReshade report, {now}"), String::new()];
    out.extend(
        header
            .iter()
            .map(|(label, value)| format!("{label}: {value}")),
    );
    for (title, details, log) in games {
        out.push(String::new());
        out.push(format!("== {title}"));
        out.extend(details.iter().map(|(k, v)| format!("{k}: {}", shown(v))));
        out.push("-- ReShade.log (end)".into());
        out.push(if log.is_empty() {
            "(none)".into()
        } else {
            log.clone()
        });
    }
    out.extend([
        String::new(),
        "== Plugin log (end)".into(),
        if plugin_log.is_empty() {
            "(none)".into()
        } else {
            plugin_log.to_owned()
        },
        String::new(),
    ]);
    out.join("\n")
}

/// A line of the plugin's log. Users share that file, so it holds no account name either.
pub fn log(level: dk::plugin::Level, message: &str) {
    let home = dk::user_home().unwrap_or_default();
    dk::plugin::log(level, &without_home(message, &home.to_string_lossy()));
}

/// The home folder as ~, also as Wine writes it (Z:\home\name) and as a list escapes that: it holds the account's name.
pub fn without_home(text: &str, home: &str) -> String {
    let home = home.trim_end_matches('/');
    if home.is_empty() {
        return text.to_owned();
    }
    text.replace(home, "~")
        .replace(&home.replace('/', "\\"), "~")
        .replace(&home.replace('/', "\\\\"), "~")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_report_has_no_account_name() {
        let text = "exe: /home/ann/Games/x.exe\nLoading Z:\\home\\ann\\homebrew\\a.fx";
        assert_eq!(
            without_home(text, "/home/ann/"),
            "exe: ~/Games/x.exe\nLoading Z:~\\homebrew\\a.fx"
        );
        assert_eq!(without_home(text, ""), text);
    }

    #[test]
    fn an_error_listed_in_a_report_has_no_account_name() {
        let log = json!({"errors": ["Failed to load 'Z:\\home\\ann\\homebrew\\Foo.fx'"]});
        let text = report(
            "now",
            &[],
            &[("Game".into(), vec![("log", log)], "".into())],
            "",
        );
        let text = without_home(&text, "/home/ann");
        assert!(text.contains("Foo.fx") && !text.contains("ann"), "{text}");
    }

    #[test]
    fn a_report_shows_values_as_it_always_has() {
        for (value, want) in [
            (json!(null), "None"),
            (json!("a"), "a"),
            (json!([1, "a", 2.5, true]), "[1, 'a', 2.5, True]"),
            (json!({"a": 1.0, "b": null}), "{'a': 1.0, 'b': None}"),
            (
                json!([r"Z:\a", "it's", "\"it's\""]),
                r#"['Z:\\a', "it's", '"it\'s"']"#,
            ),
            (json!(1766400000.25), "1766400000.25"),
        ] {
            assert_eq!(shown(&value), want);
        }
    }

    #[test]
    fn a_log_tells_its_version_errors_and_hdr() {
        let dir = std::env::temp_dir().join(format!("reshade-diag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let folder = dir.to_string_lossy().into_owned();
        assert_eq!(reshade_log(&folder).view()["found"], json!(false));
        std::fs::write(
            dir.join(LOG),
            "11:00:00:000 [1] | INFO  | Initializing crosire's ReShade version '6.8.0' (64-bit) ...\n\
             x | ERROR | a\nx | ERROR | a\nx | WARN | w\nx | INFO | [AutoHDR] no HDR support\nshort | line\n",
        )
        .unwrap();
        let log = reshade_log(&folder).view();
        assert_eq!(log["version"], "6.8.0");
        assert_eq!(log["errors"], json!(["a"]));
        assert_eq!(
            (log["warnings"].clone(), log["autohdr"].clone()),
            (json!(1), json!("no_hdr"))
        );
        assert_eq!(
            tail(&dir.join(LOG), 2),
            "x | INFO | [AutoHDR] no HDR support\nshort | line"
        );
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(os_release(Path::new("/nonexistent")), "unknown");
    }

    use crate::tests::{Scratch, cases};
    use proptest::collection::vec;
    use proptest::option;
    use proptest::prelude::*;
    use proptest::sample::{Index, select};

    /// A log line's level and message.
    fn logged() -> impl Strategy<Value = (&'static str, String)> {
        let hdr = select(vec![
            "[AutoHDR] no HDR support",
            "[AutoHDR] loaded",
            "[AutoHDR] DXGI swapchain colour space DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 set",
        ]);
        let message = prop_oneof![4 => "m[ -~ż]{0,12}[a-d|]", 1 => hdr.prop_map(str::to_owned)];
        (select(vec!["ERROR", "WARN", "INFO", "DEBUG"]), message)
    }

    proptest! {
        #![proptest_config(cases(64))]

        #[test]
        fn a_log_gives_its_last_errors_and_counts_its_warnings(
            lines in vec((logged(), option::of("[a-z ]{0,8}\\|?[a-z ]{0,8}")), 0..14),
            version in "[0-9]{1,2}\\.[0-9]{1,2}\\.[0-9]{1,2}",
            cut in any::<Index>(),
            bytes in vec(any::<u8>(), 0..200),
        ) {
            let start = "Initializing crosire's ReShade version";
            let mut text = format!("11:00 [1] | INFO  | {start} '{version}.9' (64-bit)\r\n");
            let mut errors: Vec<&str> = vec![];
            for ((level, message), junk) in &lines {
                // a line of another form between them
                if let Some(junk) = junk {
                    text += &format!("{junk}\r\n");
                }
                text += &format!("11:00 [1] | {level:5} | {message}\r\n");
                if *level == "ERROR" && !errors.contains(&message.as_str()) {
                    errors.push(message);
                }
            }
            let dir = Scratch::new("log");
            let folder = dir.0.to_string_lossy().into_owned();
            dir.file(LOG, &text);
            let log = reshade_log(&folder).view();
            prop_assert_eq!(&log["version"], &version);
            prop_assert_eq!(&log["errors"], &json!(errors[errors.len().saturating_sub(5)..]));
            let warnings = lines.iter().filter(|l| l.0.0 == "WARN").count();
            prop_assert_eq!(&log["warnings"], &json!(warnings));
            let said = |part: &str| lines.iter().any(|l| l.0.1.contains(part));
            let autohdr = match () {
                () if said("P2020 set") => "on",
                () if said("no HDR support") => "no_hdr",
                () if said("[AutoHDR]") => "off",
                () => "",
            };
            prop_assert_eq!(&log["autohdr"], autohdr);
            for data in [&text.as_bytes()[..cut.index(text.len())], &bytes] {
                let path = dir.file(LOG, data);
                prop_assert!(reshade_log(&folder).modified.is_some());
                prop_assert!(tail(&path, 3).split('\n').count() <= 3);
            }
        }

        #[test]
        fn the_system_is_named_from_any_os_release(
            name in "[A-Za-z0-9ż .=]{0,8}",
            version in "[0-9.=]{0,8}",
            build in "[A-Za-z0-9ż .=]{0,8}",
            junk in "[a-z# ]{0,12}",
            cut in any::<Index>(),
            bytes in vec(any::<u8>(), 0..100),
        ) {
            let text = format!(
                "{junk}\nNAME=\"{name}\"\nVERSION_ID={version}\nID=x\nBUILD_ID=\"{build}\"\n"
            );
            let dir = Scratch::new("os");
            let read = |data: &[u8]| os_release(&dir.file("os-release", data));
            let want = format!("{name} {version} {build}");
            let want = if want.trim().is_empty() { "unknown" } else { want.trim() };
            prop_assert_eq!(read(text.as_bytes()), want);
            prop_assert!(!read(&text.as_bytes()[..cut.index(text.len())]).is_empty());
            prop_assert!(!read(&bytes).is_empty());
        }
    }

    #[test]
    fn a_huge_log_is_read_from_its_end() {
        let line = "x | WARN | old\n";
        let many = MAX_READ as usize / line.len();
        let text = format!(
            "x | INFO | ReShade version '6.8.0'\nx | ERROR | first\n{}x | ERROR | last\n",
            line.repeat(many + 1)
        );
        let dir = Scratch::new("huge-log");
        dir.file(LOG, text);
        let log = reshade_log(&dir.0.to_string_lossy()).view();
        assert_eq!(log["version"], "6.8.0");
        assert_eq!(log["errors"], json!(["last"]));
        assert!(log["warnings"].as_u64().unwrap() <= many as u64);
    }

    #[test]
    fn the_first_line_of_the_part_read_counts_only_when_it_is_whole() {
        let start = "time | ERROR | first\n";
        let warning = "x | WARN | w\n";
        let many = (MAX_READ as usize - start.len()) / warning.len();
        let mut text = format!("{start}{}", warning.repeat(many));
        text += &"x".repeat(MAX_READ as usize - text.len());
        let dir = Scratch::new("cut-log");
        // the same bytes are read each time; with "12:00 " in front of them their first line is half of one
        for (before, errors) in [("", json!(["first"])), ("12:00 ", json!([]))] {
            dir.file(LOG, format!("{before}{text}"));
            let log = reshade_log(&dir.0.to_string_lossy()).view();
            assert_eq!(log["errors"], errors, "{before:?}");
            assert_eq!(log["warnings"], json!(many), "{before:?}");
        }
    }

    /// The folder is read from the environment, so the test runs itself again in a process that has it set.
    #[test]
    fn without_a_log_from_decky_the_newest_in_the_folder_is_the_plugins() {
        if let Some(newest) = std::env::var_os("RESHADE_TEST_CHILD") {
            let path = plugin_log_path();
            assert_eq!(path.file_name(), Some(newest.as_ref()), "{path:?}");
            return;
        }
        let dir = Scratch::new("log-folder");
        let logs = ["a.log", "b.log", "c.log"];
        // each is the newest once: the folder may list them in any order
        for newest in logs {
            let times = logs.map(|name| (name, if name == newest { 30 } else { 10 }));
            for (name, time) in times.into_iter().chain([("d.txt", 40)]) {
                let file = std::fs::File::create(dir.0.join(name)).unwrap();
                let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(time);
                file.set_modified(time).unwrap();
            }
            let run = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("without_a_log_from_decky_the_newest_in_the_folder_is_the_plugins")
                .env_remove("DRL_PLUGIN_LOG")
                .env_remove("DECKY_PLUGIN_LOG")
                .env("DECKY_PLUGIN_LOG_DIR", &dir.0)
                .env("RESHADE_TEST_CHILD", newest)
                .output()
                .unwrap();
            assert!(run.status.success(), "{run:?}");
            let said = String::from_utf8_lossy(&run.stdout);
            assert!(said.contains("1 passed"), "{said}"); // the name above is this test's
        }
    }
}
