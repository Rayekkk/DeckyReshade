// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;
use crate::paths::text as s;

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

/// An image with its import table and the DLLs' names in two later sections, each with other addresses in memory than
/// in the file; "" is the table's empty last entry.
fn pe_in_sections(bits: u32, opt_len: usize, imports: &[&str]) -> Vec<u8> {
    let dirs = if bits == 32 { 96 } else { 112 };
    let (mut table, mut names) = (vec![], vec![0u8; 8]);
    for name in imports {
        let mut entry = [0u8; 20];
        if !name.is_empty() {
            entry[12..16].copy_from_slice(&(0x1200 + names.len() as u32).to_le_bytes());
        }
        table.extend(entry);
        names.extend(name.bytes().chain([0]));
    }
    names.resize(0x100, 0);
    let mut image = pe(bits, &[]);
    image.truncate(0x40 + 24);
    image[0x46] = 3;
    image[0x54..0x56].copy_from_slice(&(opt_len as u16).to_le_bytes());
    let mut opt = vec![0u8; opt_len.max(dirs + 16)];
    opt[dirs + 8..dirs + 12].copy_from_slice(&0x1100u32.to_le_bytes());
    image.extend(&opt[..opt_len]);
    // size in memory, address, size in the file, place there: the table starts where the first section ends, and the
    // names reach past their section's size in memory
    for section in [
        [0x80u32, 0x1000, 0x100, 0x200],
        [0x100, 0x1100, 0x100, 0x400],
        [8, 0x1200, 0x100, 0x300],
    ] {
        image.extend([0u8; 8]);
        image.extend(section.iter().flat_map(|v| v.to_le_bytes()));
        image.extend([0u8; 16]);
    }
    image.resize(0x300, 0);
    [image, names, table].concat()
}

#[test]
fn imports_are_found_in_any_section_and_end_where_their_table_does() {
    let dir = Scratch::new("sections");
    let read = |image: &[u8]| {
        let info = pe_info(&dir.file("game.exe", image)).unwrap();
        (info.bits, info.imports.into_iter().collect::<Vec<_>>())
    };
    for (bits, dirs) in [(32, 96), (64, 112)] {
        let all = ["D3D9.dll", "kernel32.dll", "", "d3d12.dll"];
        let image = |opt_len| pe_in_sections(bits, opt_len, &all);
        let two = vec!["d3d9.dll".to_owned(), "kernel32.dll".to_owned()];
        assert_eq!(read(&image(dirs + 128)), (bits, two));
        // the shortest header that has the import table's place, and one a byte shorter
        assert_eq!(read(&image(dirs + 16)).1.len(), 2);
        assert_eq!(read(&image(dirs + 15)), (bits, vec![]));
        // the file ends inside the table's second entry
        let cut = &image(dirs + 128)[..0x400 + 39];
        assert_eq!(read(cut), (bits, vec!["d3d9.dll".to_owned()]));
    }
}

#[test]
fn a_pe_header_and_imports_are_read() {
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
fn executables_are_scored_by_what_they_look_like() {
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
fn each_rule_for_the_real_executable_counts_by_itself() {
    for (exe, size, points) in [
        ("a.exe", 0, 0.0),
        ("a.exe", 3 << 20, 3.0),
        ("b/c/a.exe", 0, -10.0),
        ("a-shipping.exe", 0, 500.0),
        // named after the game, in part or with more
        ("Quest.exe", 0, 200.0),
        ("Our Quest 2 DX11.exe", 0, 200.0),
        ("ż.exe", 0, 0.0), // nothing to compare
        ("a-launcher.exe", 0, -300.0),
        ("x64Vk/a.exe", 0, -405.0),
        ("a_vulkan.exe", 0, -400.0),
        ("setup.exe", 0, -1000.0),
    ] {
        assert_eq!(score(exe, size, "Our Quest 2"), points, "{exe}, {size}");
    }
    assert_eq!(score("a.exe", 0, "日本"), 0.0);
}

#[test]
fn a_binary_vdf_is_read() {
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
        // the renderer names the only API, or a newer one than the launcher
        (
            vec![
                (exe, plain()),
                ("UnityPlayer.dll", naming(plain(), "d3d11.dll")),
            ],
            ("dxgi", "strings"),
        ),
        (
            vec![
                (exe, naming(pe(64, &["opengl32.dll"]), "d3d9.dll")),
                ("UnityPlayer.dll", naming(plain(), "d3d12.dll")),
            ],
            ("dxgi", "strings"),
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
    // good ones, not named as a manifest is
    for (id, name) in [(1, "appmanifest_1.acf.tmp"), (2, "other.acf")] {
        steam.app(&steam.root, id, name, "Beta");
        std::fs::rename(apps.join(format!("appmanifest_{id}.acf")), apps.join(name)).unwrap();
    }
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
        found.iter().map(|c| c.exe.clone()).collect()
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

#[test]
#[cfg(unix)]
fn a_running_executable_is_marked_and_offered_first() {
    use crate::tests::Running;
    let dir = Scratch::new("running");
    for name in ["My Game.exe", "Other.exe", "bin/Game.exe"] {
        dir.file(name, pe(64, &[]));
    }
    let folder = basename(&s(&dir.0)).to_owned(); // no other test's game has it
    let game = Game {
        appid: 10,
        name: "My Game".into(),
        install_dir: s(&dir.0),
        exe: Some("Other.exe".into()),
        nonsteam: true,
    };
    let offered = || -> Vec<(String, bool)> {
        let (found, _) = inspect(&game);
        found
            .iter()
            .map(|c| {
                let name = c.exe.clone();
                (name, c.running)
            })
            .collect()
    };
    let run = |folder: &str| {
        let name = format!(r"S:\steamapps\common\{folder}\bin\GAME.exe");
        Running::new(&name, ("X", "1"))
    };
    let order = |names: [(&str, bool); 3]| names.map(|(n, running)| (n.to_owned(), running));
    let closed = order([
        ("Other.exe", false),
        ("My Game.exe", false),
        ("bin/Game.exe", false),
    ]);
    let other = run(&format!("{folder}-2"));
    assert_eq!(offered(), closed, "another game's Game.exe");
    let running = run(&folder);
    let open = order([
        ("bin/Game.exe", true),
        ("Other.exe", false),
        ("My Game.exe", false),
    ]);
    assert_eq!(offered(), open);
    drop((other, running));
    assert_eq!(offered(), closed);
}

#[test]
#[cfg(unix)]
fn a_running_executable_that_looks_like_a_launcher_is_still_offered_first() {
    use crate::tests::Running;
    let dir = Scratch::new("running-launcher");
    for name in ["My Game.exe", "Other.exe", "Launcher.exe"] {
        dir.file(name, pe(64, &[]));
    }
    let folder = basename(&s(&dir.0)).to_owned(); // no other test's game has it
    let game = Game {
        appid: 10,
        name: "My Game".into(),
        install_dir: s(&dir.0),
        exe: Some("Other.exe".into()),
        nonsteam: true,
    };
    let offered = || -> Vec<String> {
        let (found, _) = inspect(&game);
        found.iter().map(|c| c.exe.clone()).collect()
    };
    assert!(score("Launcher.exe", 0, &game.name) < 0.0);
    assert_eq!(offered(), ["Other.exe", "My Game.exe", "Launcher.exe"]);
    let name = format!(r"S:\steamapps\common\{folder}\Launcher.exe");
    let _running = Running::new(&name, ("X", "1"));
    assert_eq!(offered(), ["Launcher.exe", "Other.exe", "My Game.exe"]);
}

#[test]
fn a_game_steam_named_only_by_its_number_has_its_folders_name() {
    let steam = Scratch::new("numbered");
    for (id, name, folder) in [
        (588650, "appid_588650", "Dead Cells"),
        (7, "appid_588650", "Other"),
        (8, "Hades", "Hades Folder"),
    ] {
        steam.file(
            &format!("steamapps/appmanifest_{id}.acf"),
            format!("\"appid\" \"{id}\"\n\"name\" \"{name}\"\n\"installdir\" \"{folder}\"\n"),
        );
        std::fs::create_dir_all(steam.0.join("steamapps/common").join(folder)).unwrap();
    }
    let games = scan(&steam.0);
    let names: Vec<_> = games.iter().map(|g| (g.appid, g.name.as_str())).collect();
    assert_eq!(
        names,
        [(7, "appid_588650"), (588650, "Dead Cells"), (8, "Hades")]
    );
}

#[test]
fn a_quote_or_backslash_in_a_name_is_read_as_steam_wrote_it() {
    let steam = Scratch::new("names");
    std::fs::create_dir_all(steam.0.join("steamapps/common/Game")).unwrap();
    for (id, written) in [
        (1, r#"\"Glow Ball\" - The billiard puzzle game"#),
        (2, r#"\"A\""#),
        (3, r"A\\B"),
        (4, r"Ends\\"),
        (5, r"\\new"),
    ] {
        let text = format!(
            "\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"name\"\t\t\"{written}\"\n\t\"installdir\"\t\t\"Game\"\n}}\n"
        );
        steam.file(&format!("steamapps/appmanifest_{id}.acf"), text);
    }
    let mut seen: Vec<_> = scan(&steam.0)
        .into_iter()
        .map(|g| (g.appid, g.name))
        .collect();
    seen.sort();
    let want = [
        (1, r#""Glow Ball" - The billiard puzzle game"#),
        (2, r#""A""#),
        (3, r"A\B"),
        (4, r"Ends\"),
        (5, r"\new"),
    ];
    assert_eq!(seen, want.map(|(id, name)| (id, name.to_owned())));
}

// ---- generated files ----

use crate::tests::{Scratch, cases};
use dk::steam::Kv;
use dk::steam::fake::{binary_bytes, text_bytes};
use proptest::collection::vec;
use proptest::prelude::*;
use proptest::sample::{Index, select};

// Windows has no quote in a file name
const QUOTED: &str = if cfg!(unix) { "Say \"Hi\"" } else { "Say Hi" };
const CARD: &str = if cfg!(unix) {
    "karta \"ż\"\\"
} else {
    "karta ż"
};
const FOLDERS: [&str; 5] = ["Game", "Zażółć gęślą", "a b.c", "日本", QUOTED];

fn kv(value: &str) -> Kv {
    Kv::Text(value.into())
}

/// What an app manifest says besides its name: text after the app id, the folder, and whether the game is listed.
fn manifest() -> impl Strategy<Value = (&'static str, Option<&'static str>, bool)> {
    prop_oneof![
        4 => select(FOLDERS.to_vec()).prop_map(|d| ("", Some(d), true)),
        // no folder of that name, or one that leads out of the library
        2 => select(vec!["Gone", "", ".", "..", "../..", "a/b", "a\\b", "/"])
            .prop_map(|d| ("", Some(d), false)),
        1 => Just(("", None, false)),
        1 => select(vec!["x", "-", " ", "99999999999999999999", "\u{0663}"])
            .prop_map(|id| (id, Some("Game"), false)),
    ]
}

/// A shortcut Steam could hold, or one that starts no Windows game.
#[derive(Clone, Debug)]
enum Entry {
    Good { name: String, quoted: bool },
    NotAMap,
    NoId,
    TextId,
    Native,
    Deleted,
}

fn entry() -> impl Strategy<Value = Entry> {
    let name = vec(
        any::<char>().prop_filter("ends the text", |c| *c != '\0'),
        0..12,
    );
    prop_oneof![
        4 => (name, any::<bool>())
            .prop_map(|(name, quoted)| Entry::Good { name: name.into_iter().collect(), quoted }),
        1 => select(vec![Entry::NotAMap, Entry::NoId, Entry::TextId, Entry::Native, Entry::Deleted]),
    ]
}

proptest! {
    #![proptest_config(cases(64))]

    #[test]
    fn every_good_manifest_is_listed_whatever_the_others_hold(
        apps in vec((manifest(), r#"([^\r\n\t]|["\\]){0,16}"#, any::<bool>(), any::<Option<Index>>()), 0..6),
        garbage in vec(any::<u8>(), 0..60),
    ) {
        let steam = Scratch::new("manifests");
        let card = steam.0.join(CARD);
        let library = |path: &Path| Kv::Map(vec![("path".into(), kv(&s(path)))]);
        let folders = Kv::Map(vec![("0".into(), library(&steam.0)), ("1".into(), library(&card))]);
        steam.file(
            "steamapps/libraryfolders.vdf",
            text_bytes(&vec![("libraryfolders".into(), folders)]),
        );
        steam.file("steamapps/appmanifest_1.acf", &garbage);
        let (mut whole, mut possible) = (vec![], vec![]);
        for (i, ((id, dir, good), name, on_card, cut)) in apps.iter().enumerate() {
            let library = if *on_card { &card } else { &steam.0 };
            let apps = library.join("steamapps");
            for dir in FOLDERS {
                std::fs::create_dir_all(apps.join("common").join(dir)).unwrap();
            }
            let appid = 100 + i as u64;
            let mut state = vec![
                ("appid".into(), kv(&format!("{appid}{id}"))),
                ("name".into(), kv(name)),
                ("StateFlags".into(), kv("4")),
            ];
            state.extend(dir.map(|d| ("installdir".into(), kv(d))));
            let mut data = text_bytes(&vec![("AppState".into(), Kv::Map(state))]);
            if let Some(cut) = cut {
                data.truncate(cut.index(data.len()));
            }
            std::fs::write(apps.join(format!("appmanifest_{appid}.acf")), data).unwrap();
            if *good && !TOOLS.is_match(name) {
                let dir = apps.join("common").join(dir.unwrap());
                possible.push((appid, name.clone(), s(&dir)));
                whole.extend(cut.is_none().then_some(appid));
            }
        }
        let found = scan(&steam.0);
        for game in &found {
            let seen = (game.appid, game.name.clone(), game.install_dir.clone());
            prop_assert!(possible.contains(&seen), "{seen:?}");
        }
        for appid in whole {
            prop_assert_eq!(found.iter().filter(|g| g.appid == appid).count(), 1, "{}", appid);
        }
    }

    #[test]
    fn every_good_shortcut_is_listed_whatever_the_others_hold(
        entries in vec(entry(), 0..6),
        cut in any::<Index>(),
        garbage in vec(any::<u8>(), 0..60),
    ) {
        let steam = Scratch::new("shortcuts");
        let exe = s(&steam.file("Moje gry ż/Run.EXE", "x")).replace('\\', "/");
        let (mut map, mut want) = (vec![], vec![]);
        for (i, entry) in entries.iter().enumerate() {
            let id = 3_000_000_000 + i as u32; // above i32, as Steam's are
            let mut fields = vec![
                ("appid".to_owned(), Kv::U32(id)),
                ("AppName".into(), kv("x")),
                ("Exe".into(), kv(&exe)),
                ("LastPlayTime".into(), Kv::U32(0)),
                ("f".into(), Kv::F32(1.5)),
                ("u".into(), Kv::U64(u64::MAX)),
                ("i".into(), Kv::I64(-1)),
                ("tags".into(), Kv::Map(vec![("0".into(), kv("RPG"))])),
            ];
            match entry {
                Entry::Good { name, quoted } => {
                    fields[1].1 = kv(name);
                    if *quoted {
                        fields[2] = ("exe".into(), kv(&format!("\"{exe}\"")));
                    }
                    want.push(Game {
                        appid: id.into(),
                        name: if name.is_empty() { "Run.EXE".into() } else { name.clone() },
                        install_dir: dirname(&exe),
                        exe: Some("Run.EXE".into()),
                        nonsteam: true,
                    });
                }
                Entry::NotAMap => {}
                Entry::NoId => drop(fields.remove(0)),
                Entry::TextId => fields[0].1 = kv("7"),
                Entry::Native => fields[2].1 = kv("/usr/bin/true"),
                Entry::Deleted => fields[2].1 = kv("/nowhere/game.exe"),
            }
            let value = match entry {
                Entry::NotAMap => Kv::U32(id),
                _ => Kv::Map(fields),
            };
            map.push((i.to_string(), value));
        }
        let data = binary_bytes(&vec![("shortcuts".into(), Kv::Map(map))]);
        steam.file("userdata/1/config/shortcuts.vdf", &garbage);
        steam.file("userdata/2/config/shortcuts.vdf", &data);
        prop_assert_eq!(&shortcuts(&steam.0), &want);
        steam.file("userdata/2/config/shortcuts.vdf", &data[..cut.index(data.len())]);
        prop_assert!(shortcuts(&steam.0).iter().all(|g| want.contains(g)));
    }

    #[test]
    fn a_program_gives_its_bitness_and_imports(
        wide in any::<bool>(),
        names in vec("[A-Za-z0-9_.é-]{1,40}", 0..8),
        at in any::<Index>(),
        change in vec(any::<u8>(), 1..8),
    ) {
        let bits = if wide { 64 } else { 32 };
        let list: Vec<&str> = names.iter().map(String::as_str).collect();
        let good = pe(bits, &list);
        let dir = Scratch::new("pe");
        let read = |data: &[u8]| pe_info(&dir.file("game.exe", data));
        // each byte that is not ASCII is one replacement character
        let imports = names
            .iter()
            .map(|n| n.to_lowercase().replace('é', "\u{fffd}\u{fffd}"))
            .collect();
        prop_assert_eq!(read(&good), Some(PeInfo { bits, imports }));
        let at = at.index(good.len());
        prop_assert!(read(&good[..at]).is_none_or(|i| i.bits == bits));
        let mut bad = good;
        bad.splice(at..(at + change.len()).min(bad.len()), change);
        prop_assert!(read(&bad).is_none_or(|i| matches!(i.bits, 32 | 64) && i.imports.len() <= 512));
    }
}

proptest! {
    #![proptest_config(cases(256))]

    /// Mostly the bytes that mean something, so the reader gets far.
    #[test]
    fn any_bytes_are_a_map_or_refused(
        data in vec(
            prop_oneof![3 => 0..=0x0Bu8, 2 => select(b"aZ\xff".to_vec()), 1 => any::<u8>()],
            0..200,
        ),
    ) {
        if let Some((map, _)) = binary_map(&data, 0, 0) {
            prop_assert!(map.len() <= data.len() / 2);
        }
    }

    #[test]
    fn maps_nest_to_a_limit(depth in prop_oneof![0..1200usize, 899..903usize, Just(100_000)]) {
        let read = binary_map(&b"\x00a\0".repeat(depth), 0, 0);
        prop_assert_eq!(read.is_some(), depth <= 900);
    }
}

#[test]
fn an_endless_import_table_is_read_to_a_limit() {
    let names: Vec<String> = (0..600).map(|i| format!("{i}.dll")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let dir = Scratch::new("imports");
    let info = pe_info(&dir.file("game.exe", pe(64, &names))).unwrap();
    assert_eq!(info.imports.len(), 512);
}
