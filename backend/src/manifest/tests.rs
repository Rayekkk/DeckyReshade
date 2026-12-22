// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;
use crate::tests::{Scratch, any_json, cases};

use proptest::collection::vec;
use proptest::option;
use proptest::prelude::*;
use proptest::sample::{Index, select};
use std::path::Path;

const FIELDS: [&str; 16] = [
    "name",
    "target_dir",
    "files",
    "exe",
    "api",
    "bits",
    "wine",
    "backups",
    "replacing",
    "engine_ini",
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

/// Whether the damaged entry is still under the game's own key.
fn id_is_70(field: Option<&str>, id: &str) -> bool {
    field.is_some() || id.is_empty()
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

    /// Without a last-good copy. Whatever stands in the place of a field: the rest of the game and the other games are
    /// read, and the file gets back every value that could not be.
    #[test]
    fn a_list_of_games_with_one_bad_entry_keeps_it_and_the_others(
        mut games in games_set_up(),
        bad in any_json(),
        field in option::of(select(FIELDS.to_vec())),
        id in "[a-z-]?",
    ) {
        let mut entry = whole_entry();
        let lost = match field {
            // no field but `theirs` takes a list
            Some(field) => {
                entry[field] = json!([bad]);
                games["70"] = entry;
                ["target_dir", "files", "backups"].contains(&field)
            }
            None => {
                match id.is_empty() {
                    true => games["70"] = json!([bad]),
                    false => games[format!("{id}70")] = entry,
                }
                true
            }
        };
        let dir = Scratch::new("bad-manifest");
        let path = dir.file("manifest.json", games.to_string());
        let mut manifest = Manifest::open(path.clone());
        prop_assert_eq!(manifest.problem.as_str(), "");
        let count = games.as_object().unwrap().len() - usize::from(lost);
        prop_assert_eq!((manifest.entries.len(), manifest.unread.len()), (count, usize::from(lost)));
        prop_assert_eq!(manifest.may_change(70, "/other").is_err(), lost && id_is_70(field, &id));
        manifest.save().unwrap();
        prop_assert_eq!(on_disk(&path), games);
    }

    /// The only record of what is in the game folders: nothing is saved over one that cannot be read.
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

/// One wrong value anywhere, side fields too, brings the last-good copy back; the copy itself never gets the damage.
#[test]
fn a_damaged_list_comes_back_from_its_last_good_copy() {
    let good = json!({"70": whole_entry(), "71": whole_entry()});
    let damaged = |key: &str, field: &str, value: Value| {
        let mut games = good.clone();
        match field {
            "" => games[key] = value,
            field => games[key][field] = value,
        }
        games
    };
    for bad in [
        damaged("70", "files", json!({"dxgi.dll": 1})),
        damaged("70", "files", Value::Null),
        damaged("70", "backups", json!([])),
        damaged("70", "target_dir", json!(5)),
        damaged("70", "wine", json!({"prefix": "/p"})),
        damaged("70", "bits", json!("64")),
        damaged("70", "engine_ini", json!({})),
        damaged("70", "", json!([])),
        damaged("070", "", whole_entry()),
        damaged("x", "", whole_entry()),
        json!([]),
        json!({"addon": true}),
    ] {
        let dir = Scratch::new("last-good");
        let path = dir.file("manifest.json", good.to_string());
        let whole = Manifest::open(path.clone());
        assert_eq!(whole.entries.len(), 2);
        let copy = std::fs::read(last_good(&path)).unwrap();
        std::fs::write(&path, bad.to_string()).unwrap();
        let mut back = Manifest::open(path.clone());
        assert_eq!(
            (back.problem.as_str(), &back.entries),
            ("", &whole.entries),
            "{bad}"
        );
        assert!(
            back.unread.is_empty() && !back.recovered.is_empty(),
            "{bad}"
        );
        assert_eq!(on_disk(&path), good, "{bad}");
        assert_eq!(std::fs::read(last_good(&path)).unwrap(), copy, "{bad}");
        back.save().unwrap();
        assert_eq!(on_disk(&last_good(&path)), good, "{bad}");
    }
}

/// Without a good copy the damaged list goes on being used, but is never made the last-good copy.
#[test]
fn a_damaged_list_never_becomes_the_last_good_copy() {
    for copy in [None, Some("{\"70\": damaged")] {
        let dir = Scratch::new("no-good");
        let mut games = json!({"70": whole_entry(), "71": whole_entry()});
        games["70"]["files"] = json!([1]);
        games["70"]["target_dir"] = json!("/other");
        games["71"]["wine"] = json!("?");
        let path = dir.file("manifest.json", games.to_string());
        if let Some(copy) = copy {
            dir.file("manifest.json.last-good", copy);
        }
        let mut manifest = Manifest::open(path.clone());
        assert_eq!((manifest.problem.as_str(), manifest.entries.len()), ("", 1));
        assert_eq!(
            manifest.may_change(70, "").unwrap_err().message(),
            UNREADABLE
        );
        assert!(
            manifest.may_change(72, "/other").is_err(),
            "the same folder"
        );
        manifest.may_change(71, "/g").unwrap();
        let mut entry = manifest.entries[&71].clone();
        entry.missed = Some(5);
        manifest.record(71, &mut entry).unwrap();
        games["71"]["missed"] = json!(5);
        assert_eq!(on_disk(&path), games);
        let there = std::fs::read_to_string(last_good(&path)).ok();
        assert_eq!(there.as_deref(), copy);
        // right again: from here on there is a good copy
        manifest.unread.clear();
        entry = manifest.entries.shift_remove(&71).unwrap();
        entry = Entry::new(&entry.name, &entry.target_dir);
        (entry.exe, entry.api, entry.bits) = ("a.exe".into(), "dxgi".into(), 64);
        manifest.record(71, &mut entry).unwrap();
        assert_eq!(on_disk(&last_good(&path)), on_disk(&path));
    }
}

/// Two records of one game: which one is right cannot be told, so both stay and nothing is done with the game.
#[test]
fn two_records_of_one_game_do_not_replace_each_other() {
    let dir = Scratch::new("twice");
    let mut second = whole_entry();
    second["name"] = json!("Second");
    let games = json!({"070": second, "70": whole_entry(), "71": whole_entry()});
    let path = dir.file("manifest.json", games.to_string());
    let mut manifest = Manifest::open(path.clone());
    assert_eq!(manifest.entries.keys().collect::<Vec<_>>(), [&71]);
    assert!(manifest.may_change(70, "").is_err());
    manifest.save().unwrap();
    assert_eq!(on_disk(&path), games);
    // alone it is the game's, as ever
    let path = dir.file("one.json", json!({"070": whole_entry()}).to_string());
    assert!(Manifest::open(path).entries.contains_key(&70));
}

#[test]
fn an_object_that_is_no_list_of_games_is_not_an_empty_list() {
    for other in [
        json!({"addon": true, "version": "latest"}),
        json!({"70": true}),
        json!({"games": {"70": whole_entry()}}),
        json!([whole_entry()]),
        json!("70"),
    ] {
        let dir = Scratch::new("no-list");
        let path = dir.file("manifest.json", other.to_string());
        let mut manifest = Manifest::open(path.clone());
        assert!(manifest.problem.contains("is damaged"), "{other}");
        assert!(manifest.save().is_err());
        assert_eq!(on_disk(&path), other);
    }
    let dir = Scratch::new("empty-list");
    let path = dir.file("manifest.json", "{}");
    assert_eq!(Manifest::open(path).problem, "");
}

/// Numbers and switches that can be read without loss count, as a hand-written list may have them.
#[test]
fn values_that_can_be_read_without_loss_are() {
    let dir = Scratch::new("by-hand");
    let mut entry = whole_entry();
    entry["bits"] = json!(32.0);
    entry["missed"] = json!(3.0);
    entry["autohdr"] = json!(1);
    entry["future"] = json!({"a": [1]});
    let games = json!({"70": entry});
    let path = dir.file("manifest.json", games.to_string());
    let mut manifest = Manifest::open(path.clone());
    let read = &manifest.entries[&70];
    assert_eq!((read.bits, read.missed), (32, Some(3)));
    assert!(read.choices.autohdr);
    manifest.save().unwrap();
    assert_eq!(on_disk(&path), games);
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
