// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;

/// A PE image importing the given DLLs (the layout of tests/_pe.py).
pub(crate) fn pe(bits: u32, imports: &[&str]) -> Vec<u8> {
    let dirs = if bits == 32 { 96 } else { 112 };
    let mut opt = vec![0u8; dirs + 16 * 8];
    opt[..2].copy_from_slice(if bits == 32 {
        &[0x0B, 0x01]
    } else {
        &[0x0B, 0x02]
    });
    let (raw_ptr, va) = (0x200usize, 0x1000u32);
    let names_at = (imports.len() + 1) * 20;
    let (mut table, mut names) = (vec![0u8; names_at], vec![]);
    for (i, name) in imports.iter().enumerate() {
        let at = va + (names_at + names.len()) as u32;
        table[i * 20 + 12..i * 20 + 16].copy_from_slice(&at.to_le_bytes());
        names.extend_from_slice(name.as_bytes());
        names.push(0);
    }
    let section = [table.clone(), names].concat();
    if !imports.is_empty() {
        opt[dirs + 8..dirs + 12].copy_from_slice(&va.to_le_bytes());
        opt[dirs + 12..dirs + 16].copy_from_slice(&(table.len() as u32).to_le_bytes());
    }
    let machine: u16 = if bits == 32 { 0x14C } else { 0x8664 };
    let mut image = vec![0u8; 0x40];
    image[..2].copy_from_slice(b"MZ");
    image[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
    image.extend_from_slice(b"PE\0\0");
    for v in [machine, 1] {
        image.extend_from_slice(&v.to_le_bytes());
    }
    image.extend_from_slice(&[0u8; 12]);
    image.extend_from_slice(&(opt.len() as u16).to_le_bytes());
    image.extend_from_slice(&0x22u16.to_le_bytes());
    image.extend_from_slice(&opt);
    let mut header = b".idata\0\0".to_vec();
    for v in [
        section.len() as u32,
        va,
        section.len() as u32,
        raw_ptr as u32,
        0,
        0,
    ] {
        header.extend_from_slice(&v.to_le_bytes());
    }
    header.extend_from_slice(&[0u8; 8]);
    image.extend_from_slice(&header);
    image.resize(raw_ptr, 0);
    image.extend_from_slice(&section);
    image
}

#[test]
fn a_pe_header_and_imports_read_as_in_python() {
    let dir = std::env::temp_dir().join(format!("reshade-games-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("game.exe");
    std::fs::write(&exe, pe(32, &["D3D9.dll", "KERNEL32.dll"])).unwrap();
    let info = pe_info(&exe).unwrap();
    assert_eq!(info.bits, 32);
    assert_eq!(
        info.imports.iter().cloned().collect::<Vec<_>>(),
        ["d3d9.dll", "kernel32.dll"]
    );
    assert_eq!(detect_api(&exe), ("d3d9", "imports"));
    std::fs::write(&exe, b"MZ not a PE").unwrap();
    assert!(pe_info(&exe).is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn executables_score_as_in_python() {
    // values from 1.1.0's _score
    assert_eq!(
        score(
            "Game/Binaries/Win64/Game-Win64-Shipping.exe",
            50 << 20,
            "The Game"
        ),
        535.0
    );
    assert_eq!(score("UnityCrashHandler64.exe", 1 << 20, "x"), -999.0);
}

#[test]
fn a_binary_vdf_reads_as_in_python() {
    let mut data = b"\x00shortcuts\0\x000\0\x02appid\0".to_vec();
    data.extend_from_slice(&(-1294967296i32).to_le_bytes());
    data.extend_from_slice(b"\x01AppName\0Game\0\x07x\0");
    data.extend_from_slice(&[0u8; 8]);
    data.extend_from_slice(b"\x08\x08\x08");
    let (map, _) = binary_map(&data, 0, 0).unwrap();
    let entry = &map["shortcuts"]["0"];
    assert_eq!(
        (entry["appid"].as_i64(), entry["appname"].as_str()),
        (Some(-1294967296), Some("Game"))
    );
    assert!(binary_map(b"\x09x\0", 0, 0).is_none());
}

#[test]
fn a_field_of_another_type_or_a_missing_end_does_not_hide_the_shortcuts() {
    let data = b"\x00shortcuts\0\x000\0\x03f\0\x08\x08\x08\x08\x0An\0\x08\x08\x08\x08\x08\x08\x08\x08\x02appid\0\x07\0\0\0\x08";
    let (map, _) = binary_map(data, 0, 0).unwrap();
    assert_eq!(map["shortcuts"]["0"], json!({"appid": 7}));
}

#[test]
fn a_damaged_shortcuts_file_never_panics() {
    let mut data =
        b"\x00shortcuts\0\x000\0\x02appid\0\x07\0\0\0\x01AppName\0Game\0\x07x\0".to_vec();
    data.extend_from_slice(b"\0\0\0\0\0\0\0\0\x08\x08\x08");
    for at in 0..data.len() {
        binary_map(&data[..at], 0, 0);
        for byte in 0..=u8::MAX {
            let mut bad = data.clone();
            bad[at] = byte;
            binary_map(&bad, 0, 0);
        }
    }
    assert!(binary_map(&b"\x00a\0".repeat(5000), 0, 0).is_none());
}

#[test]
fn a_damaged_executable_never_panics() {
    let dir = std::env::temp_dir().join(format!("reshade-badpe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("game.exe");
    let good = pe(64, &["d3d11.dll"]);
    for at in (0..good.len()).step_by(4) {
        std::fs::write(&exe, &good[..at]).unwrap();
        pe_info(&exe);
        let mut bad = good.clone();
        bad[at..].iter_mut().take(4).for_each(|b| *b = 0xFF);
        std::fs::write(&exe, bad).unwrap();
        pe_info(&exe);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_api_comes_from_the_game_files() {
    let root = std::env::temp_dir().join(format!("reshade-api-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let naming = |image: Vec<u8>, dll: &str| [image, dll.as_bytes().to_vec()].concat();
    let plain = || pe(64, &["kernel32.dll"]);
    let exe = "game.exe";
    let cases = [
        (vec![(exe, pe(64, &["d3d12.dll"]))], ("dxgi", "imports")),
        (vec![(exe, pe(32, &["d3d8.dll"]))], ("d3d9", "imports")),
        (
            vec![(exe, pe(64, &["opengl32.dll"]))],
            ("opengl32", "imports"),
        ),
        (
            vec![(exe, pe(64, &["vulkan-1.dll"]))],
            ("vulkan", "imports"),
        ),
        // loaded at run time; a newer API named beats an older one imported
        (
            vec![(exe, naming(plain(), "D3D11.dll"))],
            ("dxgi", "strings"),
        ),
        (
            vec![(exe, naming(pe(32, &["d3d9.dll"]), "d3d11.dll"))],
            ("dxgi", "strings"),
        ),
        // Unity: a small launcher, the renderer beside it
        (
            vec![(exe, plain()), ("UnityPlayer.dll", pe(64, &["d3d11.dll"]))],
            ("dxgi", "imports"),
        ),
        // the engine is a DLL
        (
            vec![(exe, plain()), ("engine.dll", pe(64, &["d3d9.dll"]))],
            ("d3d9", "imports"),
        ),
        // ReShade put there earlier says nothing about the game
        (
            vec![(exe, plain()), ("opengl32.dll", pe(64, &["d3d9.dll"]))],
            ("dxgi", "default"),
        ),
    ];
    for (case, (files, want)) in cases.into_iter().enumerate() {
        let dir = root.join(case.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        for (name, data) in files {
            std::fs::write(dir.join(name), data).unwrap();
        }
        assert_eq!(detect_api(&dir.join(exe)), want, "case {case}");
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
#[cfg(unix)]
fn the_library_is_every_game_and_nothing_else() {
    let steam = dk::steam::fake::FakeSteam::new();
    let card = steam.library("card");
    steam.app(&steam.root, 10, "Beta", "Beta");
    steam.app(&card, 20, "alpha", "Alpha");
    steam.app(&steam.root, 30, "Proton 10.0", "Proton 10.0");
    let gone = steam.app(&steam.root, 40, "Uninstalled", "Uninstalled");
    std::fs::remove_dir(gone).unwrap();
    // a manifest that leads out of the library, and a damaged one
    steam.app(&steam.root, 50, "Escape", "../../..");
    let apps = steam.root.join("steamapps");
    steam.file(&apps.join("appmanifest_60.acf"), b"\0\0\"appid\" \"6");
    let exe = steam.home.join("Games/My Game/run.exe");
    steam.file(&exe, b"x");
    // above i32, as Steam's shortcut ids are
    steam.shortcut("1", 3_000_000_000, "Shortcut", &s(&exe));
    steam.shortcut("1", 3_000_000_001, "Native", "/usr/bin/true");
    steam.shortcut("1", 3_000_000_002, "Deleted", "/nowhere/game.exe");
    steam.file(&steam.root.join("userdata/2/config/shortcuts.vdf"), b"\x09");

    let games = all_games(&steam.root);
    let seen: Vec<_> = games
        .iter()
        .map(|g| (g.appid, g.name.as_str(), g.nonsteam))
        .collect();
    assert_eq!(
        seen,
        [
            (20, "alpha", false),
            (10, "Beta", false),
            (3_000_000_000, "Shortcut", true)
        ]
    );
    assert_eq!(
        games[0].install_dir,
        s(&card.join("steamapps/common/Alpha"))
    );
    assert_eq!(games[2].install_dir, s(&steam.home.join("Games/My Game")));
    assert_eq!(games[2].exe.as_deref(), Some("run.exe"));
}

#[test]
#[cfg(unix)]
fn the_real_executable_is_offered_first() {
    let steam = dk::steam::fake::FakeSteam::new();
    let dir = steam.app(&steam.root, 10, "My Game", "MyGame");
    let shipping = "MyGame/Binaries/Win64/MyGame-Win64-Shipping.exe";
    for name in [
        "Launcher.exe",
        shipping,
        "UnityCrashHandler64.exe",
        "_CommonRedist/vcredist_x64.exe",
        "a/b/c/d/e/f/g/TooDeep.exe",
    ] {
        steam.file(&dir.join(name), &pe(64, &[]));
    }
    steam.file(&dir.join("notes.exe"), b"not a program");
    std::os::unix::fs::symlink(&dir, dir.join("loop")).unwrap();
    let game = |exe: Option<&str>| Game {
        appid: 10,
        name: "My Game".into(),
        install_dir: s(&dir),
        exe: exe.map(str::to_owned),
        nonsteam: exe.is_some(),
    };
    let offered = |g: &Game| -> Vec<String> {
        let (found, _) = inspect(g);
        found
            .iter()
            .map(|c| c["exe"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        offered(&game(None)),
        [shipping, "Launcher.exe", "UnityCrashHandler64.exe"]
    );
    // a shortcut's own executable wins
    assert_eq!(offered(&game(Some("Launcher.exe")))[0], "Launcher.exe");
    assert!(!inspect(&game(None)).1);
    // seen also in a folder that is not searched for executables
    std::fs::create_dir(dir.join("EasyAntiCheat")).unwrap();
    assert!(inspect(&game(None)).1);
}
