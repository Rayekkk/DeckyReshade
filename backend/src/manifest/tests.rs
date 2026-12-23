// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;
use crate::tests::{Scratch, any_json, cases};

use proptest::collection::vec;
use proptest::option;
use proptest::prelude::*;
use proptest::sample::{Index, select};
use std::path::Path;

/// Fields that say what was put where: a list with a wrong one is damaged. The other fields then have their defaults.
const RELIED_ON: [&str; 9] = [
    "name",
    "target_dir",
    "files",
    "exe",
    "api",
    "bits",
    "wine",
    "backups",
    "engine_ini",
];
const OTHERS: [&str; 7] = [
    "replacing",
    "enabled_at",
    "autohdr",
    "renodx",
    "renodx_file",
    "missed",
    "autohdr_warned",
];

/// A game with every field, as the plugin saves it.
fn whole_entry() -> Value {
    json!({
        "name": "Game", "target_dir": "/g", "files": {"dxgi.dll": "aa", "d3dcompiler_47.dll": "bb"},
        "exe": "game.exe", "api": "dxgi", "bits": 64, "theirs": ["AutoHDR.addon64"],
        "wine": {"prefix": "/p", "exe": "game.exe", "dll": "dxgi"}, "backups": {"dxgi.dll": "cc"},
        "replacing": {"dxgi.dll": "dd"},
        "engine_ini": {"path": "/p/Engine.ini", "existed": true, "mode": 420, "sha256": "ee"},
        "enabled_at": "2026-10-27T10:00:00", "autohdr": true, "renodx": "Mod", "renodx_file": "m.addon64",
        "missed": 1, "autohdr_warned": true
    })
}

fn on_disk(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// One game as the plugin records it, with text of any kind.
fn game_entry() -> impl Strategy<Value = Value> {
    let text = any::<String>;
    let files = vec((text(), "[0-9a-f]{64}"), 0..3);
    (text(), "/.*", any::<bool>(), files, any::<[bool; 3]>()).prop_map(
        |(name, dir, wide, files, [wine, backups, ini])| {
            let files: Map<String, Value> = files.into_iter().map(|(n, d)| (n, json!(d))).collect();
            let mut e = json!({"name": name, "target_dir": dir, "files": files, "exe": "a/x.exe",
                               "api": "dxgi", "bits": if wide { 64 } else { 32 }});
            if wine {
                e["wine"] = json!({"prefix": dir, "exe": "x.exe", "dll": "opengl32"});
            }
            if backups {
                e["backups"] = json!(files);
            }
            if ini {
                e["engine_ini"] = json!({"path": dir, "existed": true, "mode": null, "sha256": ""});
            }
            e
        },
    )
}

fn games_set_up() -> impl Strategy<Value = Value> {
    vec((any::<u32>(), game_entry()), 1..4)
        .prop_map(|g| Value::Object(g.into_iter().map(|(id, e)| (id.to_string(), e)).collect()))
}

proptest! {
    #![proptest_config(cases(64))]

    #[test]
    fn the_list_of_games_is_read_back_as_it_was_saved(
        games in games_set_up(),
        cut in any::<Index>(),
    ) {
        let dir = Scratch::new("manifest");
        let text = games.to_string();
        let path = dir.file("manifest.json", &text);
        let mut manifest = Manifest::open(path.clone());
        let count = games.as_object().unwrap().len();
        prop_assert_eq!((manifest.problem.as_str(), manifest.entries.len()), ("", count));
        manifest.save().unwrap();
        prop_assert_eq!(&on_disk(&path).to_string(), &text);
        // cut off: back from its last-good copy
        std::fs::write(&path, &text.as_bytes()[..cut.index(text.len())]).unwrap();
        let back = Manifest::open(path.clone());
        prop_assert_eq!((back.problem.as_str(), &back.entries), ("", &manifest.entries));
        prop_assert!(!back.recovered.is_empty());
        prop_assert_eq!(&on_disk(&path).to_string(), &text);
    }

    /// The only record of what is in the game folders: a list with one wrong entry is left as it is.
    #[test]
    fn a_list_of_games_with_one_bad_entry_is_left_as_it_is(
        mut games in games_set_up(),
        bad in any_json(),
        field in option::of(select(RELIED_ON.to_vec())),
        id in "[a-z-]?",
    ) {
        let mut entry = whole_entry();
        match field {
            Some(field) => {
                entry[field] = json!([bad]);
                games["70"] = entry;
            }
            None if id.is_empty() => games["70"] = json!([bad]),
            None => games[format!("{id}70")] = entry,
        }
        let dir = Scratch::new("bad-manifest");
        let path = dir.file("manifest.json", games.to_string());
        let mut manifest = Manifest::open(path.clone());
        prop_assert!(!manifest.problem.is_empty() && manifest.entries.is_empty());
        prop_assert!(manifest.save().is_err());
        prop_assert_eq!(on_disk(&path), games);
    }

    /// A field that nothing relies on: the game is there without it, and the file keeps what it says.
    #[test]
    fn a_side_field_of_a_wrong_kind_costs_only_itself(
        bad in any_json(),
        field in select(OTHERS.to_vec()),
    ) {
        let mut entry = whole_entry();
        entry[field] = json!([bad]);
        let dir = Scratch::new("side-field");
        let games = json!({"70": entry, "71": whole_entry()});
        let path = dir.file("manifest.json", games.to_string());
        let mut manifest = Manifest::open(path.clone());
        prop_assert_eq!((manifest.problem.as_str(), manifest.entries.len()), ("", 2));
        prop_assert_ne!(&manifest.entries[&70], &manifest.entries[&71]);
        manifest.save().unwrap();
        prop_assert_eq!(on_disk(&path), games);
    }

    /// Nothing is saved over a list that cannot be read.
    #[test]
    fn a_list_of_games_that_is_cut_off_is_left_as_it_is(
        games in games_set_up(),
        cut in any::<Index>(),
    ) {
        let mut data = games.to_string().into_bytes();
        data.truncate(1 + cut.index(data.len() - 1)); // an empty file is a first install's
        let dir = Scratch::new("cut-manifest");
        let path = dir.file("manifest.json", &data);
        let mut manifest = Manifest::open(path.clone());
        prop_assert!(!manifest.problem.is_empty() && manifest.entries.is_empty());
        prop_assert!(manifest.save().is_err());
        prop_assert!(std::fs::read(path).unwrap() == data);
    }
}

#[test]
fn a_list_of_games_nested_without_end_is_refused() {
    let dir = Scratch::new("deep-manifest");
    let path = dir.file("manifest.json", format!("{{\"70\":{}", "[".repeat(200_000)));
    assert!(!Manifest::open(path).problem.is_empty());
}

fn last_good(path: &Path) -> std::path::PathBuf {
    let name = path.file_name().unwrap().to_str().unwrap();
    path.with_file_name(format!("{name}.last-good"))
}

fn with(key: &str, field: &str, value: Value) -> Value {
    let mut games = json!({"70": whole_entry(), "71": whole_entry()});
    match field {
        "" => games[key] = value,
        field => games[key][field] = value,
    }
    games
}

fn damaged_lists() -> Vec<Value> {
    let mut lists = vec![
        with("70", "files", json!({"dxgi.dll": 1})),
        with("70", "files", json!([])),
        with("70", "backups", json!([])),
        with("70", "target_dir", json!(5)),
        with("70", "wine", json!({"prefix": "/p"})),
        with("70", "wine", json!({})),
        with("70", "bits", json!("64")),
        with("70", "bits", json!(64.0)),
        with("70", "engine_ini", json!({})),
        with("70", "engine_ini", json!({"path": "/p"})),
        with("70", "", json!([])),
        with("70", "", json!({})),
        with("x", "", whole_entry()),
        with("", "", whole_entry()),
        json!([]),
        json!([whole_entry()]),
        json!("70"),
        json!({"addon": true}),
        json!({"games": {"70": whole_entry()}}),
    ];
    lists.extend(RELIED_ON.map(|field| with("70", field, Value::Null)));
    lists
}

/// One wrong value anywhere brings the last-good copy back; the copy itself never gets the damage.
#[test]
fn a_damaged_list_comes_back_from_its_last_good_copy() {
    let good = json!({"70": whole_entry(), "71": whole_entry()});
    for bad in damaged_lists() {
        let dir = Scratch::new("last-good");
        let path = dir.file("manifest.json", good.to_string());
        let whole = Manifest::open(path.clone());
        assert_eq!(whole.entries.len(), 2);
        let copy = std::fs::read(last_good(&path)).unwrap();
        std::fs::write(&path, bad.to_string()).unwrap();
        let back = Manifest::open(path.clone());
        assert_eq!(
            (back.problem.as_str(), &back.entries),
            ("", &whole.entries),
            "{bad}"
        );
        assert!(!back.recovered.is_empty(), "{bad}");
        assert_eq!(on_disk(&path), good, "{bad}");
        assert_eq!(std::fs::read(last_good(&path)).unwrap(), copy, "{bad}");
    }
}

/// Without a good copy nothing is taken from the damaged list, and neither file is written.
#[test]
fn a_damaged_list_without_a_good_copy_stays_as_it_is() {
    for bad in damaged_lists() {
        for copy in [None, Some("{\"70\": damaged")] {
            let dir = Scratch::new("no-good");
            let path = dir.file("manifest.json", bad.to_string());
            if let Some(copy) = copy {
                dir.file("manifest.json.last-good", copy);
            }
            let mut manifest = Manifest::open(path.clone());
            assert!(manifest.problem.contains("is damaged"), "{bad}");
            assert!(manifest.entries.is_empty(), "{bad}");
            assert!(manifest.save().is_err(), "{bad}");
            assert_eq!(on_disk(&path), bad);
            let there = std::fs::read_to_string(last_good(&path)).ok();
            assert_eq!(there.as_deref(), copy);
        }
    }
}

/// What 1.x takes is taken: empty texts and lists, whole numbers of any size, zeros before an App ID. Of two keys for
/// one game the last counts.
#[test]
fn a_list_that_is_odd_but_whole_is_read() {
    let mut odd = whole_entry();
    for field in ["name", "target_dir", "exe", "api"] {
        odd[field] = json!("");
    }
    odd["files"] = json!({});
    odd["backups"] = json!({"": ""});
    odd["bits"] = json!(-5);
    odd["engine_ini"] = json!({"path": "", "sha256": ""});
    odd["autohdr"] = json!(1);
    odd["missed"] = json!(3.0);
    odd["future"] = json!({"a": [1]});
    let dir = Scratch::new("odd");
    let list = json!({"070": whole_entry(), "71": whole_entry(), "70": odd});
    let path = dir.file("manifest.json", list.to_string());
    let mut manifest = Manifest::open(path.clone());
    assert_eq!(manifest.problem, "");
    assert_eq!(manifest.entries.keys().collect::<Vec<_>>(), [&70, &71]);
    let read = &manifest.entries[&70];
    assert_eq!((read.name.as_str(), read.missed), ("", Some(3)));
    assert!(read.choices.autohdr);
    manifest.save().unwrap();
    let saved = json!({"70": odd, "71": whole_entry()});
    assert_eq!(on_disk(&path).to_string(), saved.to_string());
    let path = dir.file("empty.json", "{}");
    assert_eq!(Manifest::open(path).problem, "");
}

/// A number that is negative or not whole is no count of sessions; it costs only itself.
#[test]
fn only_a_whole_number_counts_sessions() {
    for (saved, read) in [
        (json!(0), Some(0)),
        (json!(2.0), Some(2)),
        (json!(-1), None),
        (json!(-2.0), None),
        (json!(1.5), None),
    ] {
        let dir = Scratch::new("missed");
        let list = with("70", "missed", saved.clone());
        let manifest = Manifest::open(dir.file("manifest.json", list.to_string()));
        assert_eq!((manifest.problem.as_str(), manifest.entries.len()), ("", 2));
        assert_eq!(manifest.entries[&70].missed, read, "{saved}");
    }
}

/// What the other entry wrote is not the user's, and where the two recorded different files either can be there.
#[test]
fn an_entry_takes_over_the_records_of_another_one() {
    let files = |list: &[(&str, &str)]| -> Files {
        let owned = list.iter().map(|(n, sha)| ((*n).into(), (*sha).into()));
        owned.collect()
    };
    let mut entry = Entry::new("Game", "/game");
    entry.files = files(&[("same", "1"), ("differs", "1")]);
    entry.theirs = vec!["new".into(), "users".into()];
    let mut other = Entry::new("Shortcut", "/game");
    other.files = files(&[("same", "1"), ("differs", "2"), ("new", "3")]);
    entry.take_over(&other);
    assert_eq!(entry.theirs, ["users"]);
    let all = files(&[("same", "1"), ("differs", "1"), ("new", "3")]);
    assert_eq!(entry.files, all);
    assert_eq!(entry.replacing, files(&[("differs", "2")]));
}

/// The list that 1.0.0 and 1.1.0 made for two games (the same in both): read whole, saved back to the byte, and both
/// games turned off from it with everything that was the user's in its place.
#[test]
#[cfg(unix)]
fn a_list_of_a_released_version_is_read_saved_and_undone() {
    let dir = Scratch::new("released");
    let list = include_str!("testdata/manifest-1.x.json").replace('@', dir.0.to_str().unwrap());
    let path = dir.file("settings/manifest.json", &list);
    let (preset, compiler) = (
        crate::install::autohdr_preset().replace('\n', "\r\n"),
        "Microsoft's vs_5_1",
    );
    for (name, data) in [
        ("One/bin/game.exe", "x"),
        ("One/bin/opengl32.dll", "ReShade v1"),
        ("One/bin/d3dcompiler_47.dll", compiler),
        ("One/bin/renodx-x.addon64", "RenoDX"),
        ("Two/bin/game.exe", "x"),
        ("Two/bin/dxgi.dll", "ReShade v1"),
        ("Two/bin/d3dcompiler_47.dll", compiler),
        ("Two/bin/AutoHDR.addon64", "AutoHDR"),
        ("Two/bin/ReShadePreset.ini", preset.as_str()),
        (
            "cfg/Engine.ini",
            "[Core]\r\na=1\r\n\r\n[SystemSettings]\r\nr.AllowHDR=1\r\n",
        ),
        ("cfg/Engine.ini.deckyreshade-backup", "[Core]\r\na=1\r\n"),
        ("prefix/pfx/user.reg", "WINE REGISTRY Version 2\n"),
    ] {
        dir.file(name, data);
    }
    for game in ["One", "Two"] {
        let own = format!("{game}/bin/d3dcompiler_47.dll.deckyreshade-backup");
        dir.file(&own, "the game's own, too old");
    }
    let mut manifest = Manifest::open(path.clone());
    assert_eq!((manifest.problem.as_str(), manifest.entries.len()), ("", 2));
    let one = &manifest.entries[&70];
    assert_eq!((one.bits, one.missed, one.files.len()), (64, Some(1), 3));
    assert_eq!(one.choices.renodx_file.as_deref(), Some("renodx-x.addon64"));
    assert!(one.wine.is_some() && one.engine_ini.as_ref().unwrap().existed == Some(true));
    assert!(manifest.entries[&3_000_000_071].choices.autohdr);
    manifest.save().unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), list);
    for appid in [70, 3_000_000_071] {
        assert_eq!(
            crate::install::disable(&mut manifest, appid).unwrap(),
            [""; 0]
        );
    }
    for game in ["One", "Two"] {
        let folder = dir.0.join(game).join("bin");
        let mut left: Vec<_> = std::fs::read_dir(&folder).unwrap().collect();
        left.retain(|e| e.is_ok());
        assert_eq!(left.len(), 2, "{left:?}");
        let own = std::fs::read(folder.join("d3dcompiler_47.dll")).unwrap();
        assert_eq!(own, b"the game's own, too old");
    }
    let ini = std::fs::read(dir.0.join("cfg/Engine.ini")).unwrap();
    assert_eq!(ini, b"[Core]\r\na=1\r\n");
    assert_eq!(on_disk(&path), json!({}));
}
