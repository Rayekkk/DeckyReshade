// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;
use crate::tests::{Scratch, any_json, cases};

use proptest::collection::vec;
use proptest::prelude::*;

fn on_disk(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn settings_keep_only_known_values() {
    let dir = Scratch::new("settings");
    let saved = r#"{"addon": "yes", "version": "9.9.9", "use_launch_options": true, "x": 1}"#;
    let path = dir.file("settings.json", saved);
    let settings = Settings::load(&path);
    assert_eq!(
        settings.view(),
        json!({"addon": true, "version": "latest", "use_launch_options": true})
    );
    // a key of another version stays in the file
    settings.save(&path).unwrap();
    assert_eq!(
        on_disk(&path),
        json!({"addon": true, "version": "latest", "use_launch_options": true, "x": 1})
    );
}

/// The files 1.0.0 and 1.1.0 left (both write the same ones).
#[test]
fn files_of_a_released_version_are_read_and_saved_back() {
    let dir = Scratch::new("released-files");
    let settings = json!({"addon": false, "version": "6.4.1", "use_launch_options": true});
    let path = dir.file("settings.json", settings.to_string());
    let read = Settings::load(&path);
    assert_eq!((read.addon, read.version.as_str()), (false, "6.4.1"));
    read.save(&path).unwrap();
    assert_eq!(on_disk(&path).to_string(), settings.to_string());

    let release = json!({"latest": "6.5.1", "check_error": "", "checked_at": 1790000000.5,
                         "version": "6.4.1", "addon": false});
    let path = dir.file("release.json", release.to_string());
    let mut read = Release::load(&path);
    assert_eq!(
        (read.version.as_deref(), read.addon),
        (Some("6.4.1"), Some(false))
    );
    assert_eq!(
        (read.latest.as_deref(), read.checked_at),
        (Some("6.5.1"), Some(1790000000.5))
    );
    read.save(&path).unwrap();
    assert_eq!(on_disk(&path).to_string(), release.to_string());

    let file = "https://mqhaji.github.io/renodx/renodx-x.addon64";
    let list = json!({"mods": [
        {"name": "A", "maintainer": "m", "status": "working", "note": "", "page": "https://github.com/x",
         "engine_ini": {"SystemSettings": {"r.AllowHDR": "1"}}, "settings": {"renodx": {"Set_Path": "0"}},
         "files": {"64": file}},
        {"name": "B", "maintainer": "", "status": "wip", "note": "n", "engine": "Unity", "page": "", "files": {}},
    ], "fetched_at": 1790000000.25, "error": "", "format": 4});
    let path = dir.file("renodx.json", list.to_string());
    let read = RenodxList::load(&path);
    assert_eq!((read.mods.len(), read.format), (2, Some(RENODX_FORMAT)));
    let path = dir.0.join("saved-again.json");
    read.save(&path).unwrap();
    assert_eq!(on_disk(&path).to_string(), list.to_string());
}

/// JSON that is whole but no object is damage too.
#[test]
fn a_file_that_is_no_object_comes_back_from_its_last_good_copy() {
    let good = json!({"addon": false, "version": "6.4.1", "use_launch_options": true});
    for bad in ["[]", "null", "5", "\"6.4.1\""] {
        let dir = Scratch::new("no-object");
        let path = dir.file("settings.json", good.to_string());
        assert_eq!(Settings::load(&path).view(), good);
        std::fs::write(&path, bad).unwrap();
        assert_eq!(Settings::load(&path).view(), good, "{bad}");
        assert_eq!(on_disk(&path), good, "{bad}");
    }
}

#[test]
fn one_field_of_a_wrong_kind_costs_only_that_field() {
    let dir = Scratch::new("one-field");
    let whole = json!({"version": "6.4.1", "addon": true, "latest": "6.5.1", "checked_at": 5,
                       "check_error": "why", "future": [1]});
    for field in ["version", "addon", "latest", "checked_at", "check_error"] {
        let mut saved = whole.clone();
        saved[field] = json!([1]);
        let path = dir.file("release.json", saved.to_string());
        let mut read = Release::load(&path);
        assert_eq!(read.version.is_none(), field == "version");
        assert_eq!(read.addon.is_none(), field == "addon");
        assert_eq!(read.latest.is_none(), field == "latest");
        assert_eq!(read.checked_at.is_none(), field == "checked_at");
        assert_eq!(read.check_error.is_none(), field == "check_error");
        read.save(&path).unwrap();
        assert_eq!(on_disk(&path), saved, "{field}");
    }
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
        let dir = Scratch::new("saved-list");
        let path = dir.file("renodx.json", json!({"mods": mods}).to_string());
        let saved = RenodxList::load(&path).mods;
        prop_assert!(saved.len() <= mods.len());
        for m in &saved {
            prop_assert!(m.files.values().all(|url| renodx::source(url).is_some()), "{:?}", m);
        }
        let last = saved.last().unwrap();
        prop_assert_eq!(&last.name, "Game");
        let files = if known { json!({"64": url}) } else { json!({}) };
        prop_assert_eq!(json!(last.files), files);
    }
}
