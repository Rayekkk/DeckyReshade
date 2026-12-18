// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;

use proptest::collection::vec;
use proptest::prelude::*;

#[cfg(unix)] // game paths are Linux ones
mod calls;

#[test]
fn settings_keep_only_known_values() {
    let dir = std::env::temp_dir().join(format!("reshade-main-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    std::fs::write(
        &path,
        r#"{"addon": "yes", "version": "9.9.9", "use_launch_options": true, "x": 1}"#,
    )
    .unwrap();
    assert_eq!(
        Value::Object(load_settings(&path)),
        json!({"addon": true, "version": "latest", "use_launch_options": true})
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_missed_count_adds_as_in_python() {
    assert_eq!(plus_one(None).unwrap(), json!(1));
    assert_eq!(plus_one(Some(&json!(true))).unwrap(), json!(2));
    assert_eq!(plus_one(Some(&json!(1.5))).unwrap(), json!(2.5));
    assert_eq!(plus_one(Some(&json!("1"))).unwrap_err().name(), "TypeError");
}

/// The plugin with ReShade's add-on build installed, in a folder of its own.
fn with_addon_build(name: &str) -> (PathBuf, Reshade) {
    let dir = std::env::temp_dir().join(format!("reshade-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = Paths {
        plugin_dir: dir.join("plugin"),
        settings_dir: dir.join("settings"),
        data_dir: dir.join("data"),
        home: dir.join("home"),
    };
    for d in [
        &paths.plugin_dir,
        &paths.settings_dir,
        &paths.data_dir,
        &paths.home,
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let reshade = Reshade::new(paths);
    let version = "6.5.1";
    let variant_dir = reshade.reshade_root().join(release::variant(version, true));
    std::fs::create_dir_all(&variant_dir).unwrap();
    for bits in [32, 64] {
        std::fs::write(variant_dir.join(format!("ReShade{bits}.dll")), b"dll").unwrap();
        for extra in [
            release::compiler_path(&reshade.reshade_root(), bits),
            release::autohdr_path(&reshade.reshade_root(), bits),
        ] {
            if let Some(p) = extra.parent() {
                std::fs::create_dir_all(p).unwrap();
            }
            std::fs::write(&extra, b"bin").unwrap();
        }
    }
    let mut rel = Map::new();
    rel.insert("version".into(), json!(version));
    rel.insert("addon".into(), json!(true));
    *reshade.release.borrow_mut() = rel;
    (dir, reshade)
}

#[cfg(unix)]
#[test]
fn enable_game_with_autohdr_checks_installed_addon_release() {
    let (dir, reshade) = with_addon_build("enable-hdr");
    let game_dir = dir.join("game");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::write(game_dir.join("game.exe"), games::tests::pe(64, &[])).unwrap();

    *reshade.games.borrow_mut() = vec![games::Game {
        appid: 42,
        name: "Test Game".into(),
        install_dir: game_dir.to_string_lossy().into_owned(),
        exe: Some(game_dir.join("game.exe").to_string_lossy().into_owned()),
        nonsteam: false,
    }];
    reshade.scanned.set(true);

    // no network: the add-on's download, the first step past every check, stops at once
    reshade.cancel.cancel();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let ans = tokio::task::LocalSet::new()
        .block_on(
            &rt,
            reshade.enable_game(
                &json!(42),
                &json!("game.exe"),
                &json!("d3d11"),
                &json!(true),
                &json!(""),
                false,
            ),
        )
        .unwrap();
    assert!(
        ans["error"]
            .as_str()
            .unwrap()
            .starts_with("The AutoHDR add-on could not be downloaded"),
        "{ans}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_build_is_not_switched_back_while_it_is_being_switched() {
    let (dir, reshade) = with_addon_build("switch-back");
    // the switch to the standard build still runs: games have the add-on build until it ends
    reshade
        .settings
        .borrow_mut()
        .insert("addon".into(), json!(false));
    reshade.job.borrow_mut().0 = "Switching ReShade build…".into();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let ans = tokio::task::LocalSet::new()
        .block_on(&rt, reshade.set_setting(&json!("addon"), &json!(true)))
        .unwrap();
    assert_eq!(ans["ok"], json!(false), "{ans}");
    assert!(
        ans["error"].as_str().unwrap().starts_with("Wait for"),
        "{ans}"
    );
    assert_eq!(reshade.setting("addon"), json!(false));
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the call answers when the plugin is already stopping: no request is sent.
pub(crate) fn stopped<T>(
    call: impl AsyncFnOnce(&Cancel) -> Result<T, dk::Error>,
) -> Result<T, String> {
    let cancel = Cancel::new();
    cancel.cancel();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let answer = rt.block_on(call(&cancel));
    answer.map_err(|e| e.message().to_owned())
}

/// How the generated tests run: no regression files in the repository, fewer cases where each one writes files.
pub(crate) fn cases(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

/// An empty folder of its own, gone with the value.
pub(crate) struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("reshade-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// Writes a file, its folders made; returns its path.
    pub fn file(&self, name: &str, data: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, data).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A process that waits until the value is dropped: a shell reading a pipe, so it also ends with the tests.
#[cfg(unix)]
pub(crate) struct Running(std::process::Child);

#[cfg(unix)]
impl Running {
    /// `name`: what it is called in its command line; `var`: one more environment variable.
    pub fn new(name: &str, var: (&str, &str)) -> Self {
        use std::os::unix::process::CommandExt;
        let child = std::process::Command::new("/bin/sh")
            .arg0(name)
            .args(["-c", "read x"])
            .env(var.0, var.1)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let running = Self(child);
        // Linux shows a new process's name and environment only a moment after it started
        let started = std::time::Instant::now();
        for (file, text) in [("cmdline", name), ("environ", var.1)] {
            let path = format!("/proc/{}/{file}", running.0.id());
            while !String::from_utf8_lossy(&std::fs::read(&path).unwrap()).contains(text) {
                assert!(started.elapsed().as_secs() < 60, "{path} has no {text}");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        running
    }
}

#[cfg(unix)]
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Any JSON a damaged or foreign file can hold.
pub(crate) fn any_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<f64>().prop_map(Value::from),
        any::<String>().prop_map(Value::from),
    ];
    leaf.prop_recursive(3, 16, 4, |inner| {
        let map = vec(("name|files|64|32|[a-z]{0,3}", inner.clone()), 0..4);
        prop_oneof![
            vec(inner, 0..4).prop_map(Value::from),
            map.prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

proptest! {
    #![proptest_config(cases(32))]

    #[test]
    fn a_saved_renodx_list_keeps_only_files_of_known_authors(
        mut mods in vec(any_json(), 0..4),
        known in any::<bool>(),
        foreign in any_json(),
    ) {
        let author = if known { "mqhaji" } else { "eve" };
        let url = format!("https://{author}.github.io/renodx/renodx-x.addon64");
        mods.push(json!({"name": "Game", "files": {"64": url, "32": foreign}}));
        let (dir, reshade) = with_addon_build("saved-list");
        std::fs::write(reshade.renodx_path(), json!({"mods": mods}).to_string()).unwrap();
        reshade.start().unwrap();
        let saved = reshade.renodx.borrow()["mods"].as_array().unwrap().clone();
        std::fs::remove_dir_all(dir).unwrap();
        prop_assert_eq!(saved.len(), mods.len());
        for m in saved.iter().filter(|m| m.is_object()) {
            let files = m["files"].as_object().unwrap();
            prop_assert!(files.values().all(renodx::trusted), "{}", m);
        }
        let last = if known { json!({"64": url}) } else { json!({}) };
        prop_assert_eq!(&saved[mods.len() - 1]["files"], &last);
    }
}
