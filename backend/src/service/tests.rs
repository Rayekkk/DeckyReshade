// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;

#[cfg(unix)] // game paths are Linux ones
pub mod calls;
#[cfg(unix)]
pub mod trial;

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
    let mut release = Release::default();
    (release.version, release.addon) = (Some(version.into()), Some(true));
    *reshade.release.borrow_mut() = release;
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
    // of the right size, but not the pinned file
    std::fs::write(release::autohdr_path(&reshade.reshade_root(), 64), b"old").unwrap();

    // no network: the add-on's download, the first step past every check, stops at once
    reshade.cancel.cancel();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let ans = tokio::task::LocalSet::new()
        .block_on(
            &rt,
            Rc::new(reshade).enable_game((
                42,
                "game.exe".into(),
                "d3d11".into(),
                true,
                String::new(),
                false,
            )),
        )
        .unwrap_err();
    assert!(
        ans.message()
            .starts_with("The AutoHDR add-on could not be downloaded"),
        "{ans}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn autohdr_downloads_its_shader_package_only_when_it_is_missing() {
    let (dir, reshade) = with_addon_build("ensure-hdr");
    reshade.cancel.cancel(); // no network: every download stops at once
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let ensure = |installed: Value, listed: Option<&[(&str, &str)]>| {
        let index = reshade.shaders_root().join("index.json");
        std::fs::create_dir_all(reshade.shaders_root()).unwrap();
        std::fs::write(index, installed.to_string()).unwrap();
        let package = |&(id, name): &(&str, &str)| Package {
            id: id.into(),
            name: name.into(),
            url: "https://github.com/crosire/reshade-shaders/archive/slim.zip".into(),
            ..Default::default()
        };
        *reshade.packages.borrow_mut() = listed.map(|l| l.iter().map(package).collect());
        let done = rt.block_on(reshade.ensure_autohdr());
        done.map_err(|e| e.message().to_owned())
    };
    let (one, hdr) = (("one", "One"), (AUTOHDR_PACKAGE, "AdvancedAutoHDR"));
    // there already: not even the list is loaded
    assert_eq!(ensure(json!({AUTOHDR_PACKAGE: []}), None), Ok(()));
    let error = ensure(json!({"one": []}), Some(&[one, hdr])).unwrap_err();
    assert!(
        error.starts_with("AdvancedAutoHDR could not be downloaded: cancelled"),
        "{error}"
    );
    let error = ensure(json!({"one": []}), Some(&[one])).unwrap_err();
    assert_eq!(
        error,
        "ReShade's package list no longer has AdvancedAutoHDR."
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_start_updates_to_a_known_reshade_without_waiting_a_day() {
    let (dir, reshade) = with_addon_build("update-due"); // 6.5.1
    let due = |version: &str, checked_at: f64| {
        reshade.settings.borrow_mut().version = version.into();
        reshade.release.borrow_mut().checked_at = Some(checked_at);
        reshade.update_due()
    };
    assert!(due("latest", now()), "a newer one came with the plugin");
    assert!(!due("6.5.1", now()), "a fixed version stays");
    assert!(!due("6.5.1", 0.0));
    // the newest known is in use: reshade.me is asked once a day
    let newest = release::fallback();
    let root = reshade.reshade_root();
    let from = root.join(release::variant("6.5.1", true));
    std::fs::rename(from, root.join(release::variant(newest, true))).unwrap();
    reshade.release.borrow_mut().version = Some(newest.into());
    assert!(!due("latest", now()));
    assert!(!due("latest", now() - CHECK_EVERY / 2.0));
    assert!(due("latest", now() - CHECK_EVERY * 2.0));
    assert!(due("latest", 0.0));
    // no list of games: none could be moved, and the message about it would go
    reshade.manifest.borrow_mut().problem = "damaged".into();
    assert!(!due("latest", 0.0));
    reshade.manifest.borrow_mut().problem.clear();
    // nothing set up yet: the setup downloads it
    reshade.release.borrow_mut().version = None;
    assert!(!due("latest", 0.0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_build_is_not_switched_back_while_it_is_being_switched() {
    let (dir, reshade) = with_addon_build("switch-back");
    // the switch to the standard build still runs: games have the add-on build until it ends
    let reshade = Rc::new(reshade);
    reshade.settings.borrow_mut().addon = false;
    reshade.job.borrow_mut().task = "Switching ReShade build…".into();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let ans = tokio::task::LocalSet::new()
        .block_on(&rt, reshade.clone().set_setting(("addon".into(), true)))
        .unwrap();
    assert_eq!(ans["ok"], json!(false), "{ans}");
    assert!(
        ans["error"].as_str().unwrap().starts_with("Wait for"),
        "{ans}"
    );
    assert!(!reshade.settings.borrow().addon);
    let _ = std::fs::remove_dir_all(&dir);
}
