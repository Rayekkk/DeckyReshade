// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;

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
    // Minimal 64-bit PE header so read_pe detects 64-bit executable.
    let mut pe = vec![0u8; 128];
    pe[0..2].copy_from_slice(b"MZ");
    pe[0x3c..0x40].copy_from_slice(&0x40u32.to_le_bytes());
    pe[0x40..0x44].copy_from_slice(b"PE\0\0");
    pe[0x44..0x46].copy_from_slice(&0x8664u16.to_le_bytes());
    std::fs::write(game_dir.join("game.exe"), &pe).unwrap();

    std::fs::create_dir_all(reshade.shaders_root().join("Shaders")).unwrap();
    std::fs::create_dir_all(reshade.shaders_root().join("Textures")).unwrap();
    let idx = reshade.shaders_root().join("index.json");
    std::fs::write(
        &idx,
        json!({"packages": {AUTOHDR_PACKAGE: {"files": ["Shaders/AutoHDR.fx"]}}}).to_string(),
    )
    .unwrap();
    *reshade.games.borrow_mut() = vec![games::Game {
        appid: 42,
        name: "Test Game".into(),
        install_dir: game_dir.to_string_lossy().into_owned(),
        exe: Some(game_dir.join("game.exe").to_string_lossy().into_owned()),
        nonsteam: false,
    }];
    reshade.scanned.set(true);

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
            ),
        )
        .unwrap();
    assert_eq!(ans["ok"], json!(true), "unexpected failure: {ans}");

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
