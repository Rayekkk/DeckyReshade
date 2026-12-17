// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;
use serde_json::json;

#[test]
fn names_reduce_as_in_python() {
    // values from 1.1.0's key and base_key
    for (name, k, base) in [
        (
            "Café Owner Simulator™",
            "cafeownersimulator",
            "cafeownersimulator",
        ),
        ("Hades II (Unity Engine)", "hadesiiunityengine", "hadesii"),
        ("ÆON: The Game [Beta]", "onthegamebeta", "onthegamebeta"),
        ("", "", ""),
    ] {
        assert_eq!(
            (key(name), base_key(name)),
            (k.to_owned(), base.to_owned()),
            "{name}"
        );
    }
}

#[test]
fn only_vouched_sources_are_trusted() {
    let github = "https://github.com/mqhaji/renodx/releases/download/snapshot/renodx-x.addon64";
    let pages = "https://clshortfuse.github.io/renodx/renodx-y.addon64";
    assert!(trusted(&json!(github)) && trusted(&json!(pages)));
    assert_eq!(host(Some(&json!(pages))), "github.com/clshortfuse");
    assert_eq!(
        source(pages),
        Some((
            "clshortfuse".into(),
            "renodx".into(),
            "snapshot".into(),
            "renodx-y.addon64".into()
        ))
    );
    assert!(!trusted(&json!("https://evil.example/x")) && !trusted(&json!(5)));
    assert_eq!(host(Some(&json!("https://evil.example/x"))), "");
}

/// The wiki page's layout, with a row for each rule.
const WIKI: &str = r##"# Mods
# List
| Name | Maintainer | Links | Status |
| :--- | :--- | :--- | :--- |
| [Alpha](https://store/x) | Ann | [![Snapshot](https://img.shields.io/a)](https://mqhaji.github.io/renodx/renodx-alpha.addon64) [x](https://mqhaji.github.io/renodx/renodx-alpha.addon32) | [:white_check_mark:](# "Set HDR on") |
| Beta | Eve | [![Snapshot](https://img.shields.io/a)](https://eve.github.io/renodx/renodx-beta.addon64) | :construction: |
| Gamma | Bob | [![Nexus](https://img.shields.io/n)](https://www.nexusmods.com/g/1) | Broken |
| short | row |
## Multi-Game Mods
### Unreal Engine Extended
[Snapshot](https://mqhaji.github.io/renodx/renodx-ue.addon64)

| Name | Status | Notes |
| :--- | :--- | :--- |
| Delta | :white_check_mark: | Engine.ini |
| Epsilon | :white_check_mark: | Engine.ini. Only add `r.AllowHDR=1` |
| Zeta | :white_check_mark: | Join the Discord |
| Eta | :construction: | Upgrade Path: Off |
### Unity Engine
[Snapshot](https://eve.github.io/renodx/renodx-unity.addon64)

| Name | Status | Notes |
| :--- | :--- | :--- |
| Theta | :white_check_mark: | |
# After
"##;

#[test]
fn the_wiki_list_offers_only_files_from_known_authors() {
    let mods = parse(WIKI).unwrap();
    let names: Vec<String> = mods
        .iter()
        .map(|m| name_of(m).replace(" (Unreal Engine Extended)", "+"))
        .collect();
    // Unity's file is from an unknown account: none of its games is listed
    assert_eq!(
        names,
        [
            "Alpha", "Beta", "Gamma", "Delta+", "Epsilon+", "Zeta+", "Eta+"
        ]
    );
    let bits =
        |i: usize| -> Vec<&String> { mods[i]["files"].as_object().unwrap().keys().collect() };
    let text = |i: usize, k: &str| mods[i][k].as_str().unwrap().to_owned();
    assert_eq!(bits(0), ["64", "32"]);
    assert_eq!(text(0, "note"), "Set HDR on");
    assert!(bits(1).is_empty());
    assert_eq!(
        text(1, "page"),
        "https://eve.github.io/renodx/renodx-beta.addon64"
    );
    assert_eq!(text(2, "page"), "https://www.nexusmods.com/g/1");
    assert_eq!(
        [0, 1, 2].map(|i| text(i, "status")),
        ["working", "wip", "other"]
    );
    // engine mods: installable only when working and without steps done by hand
    assert_eq!([3, 4, 5, 6].map(|i| bits(i).len()), [1, 1, 0, 0]);
    assert_eq!(mods[3]["engine_ini"], Value::Object(engine_ini_all()));
    assert_eq!(
        mods[4]["engine_ini"],
        json!({"SystemSettings": {"r.AllowHDR": "1"}})
    );
    let path_off = json!({"renodx": {"Set_Path": "0"}});
    let settings = [3, 4, 5, 6].map(|i| mods[i].get("settings") == Some(&path_off));
    assert_eq!(settings, [true, true, false, true]);

    assert!(parse("another page").is_err());
    let empty = parse("# Mods\n# List\nno table").unwrap_err();
    assert!(empty.message().contains("empty"), "{empty}");
}

#[test]
fn a_game_gets_the_mod_that_can_be_installed() {
    let mods = [
        json!({"name": "God of War", "files": {}}),
        json!({"name": "God of War (2018)", "files": {"64": "x"}}),
        json!({"name": "Hades", "files": {}}),
        json!({"name": "™", "files": {"64": "x"}}),
    ];
    let tables = index(&mods);
    let found = |name: &str| find(name, &mods, &tables);
    assert_eq!(found("God of War™"), Some(1));
    assert_eq!(found("HADES"), Some(2), "only a link: still named");
    assert_eq!(found("Hades II"), None);
    assert_eq!(found("原神"), None, "nothing left of the name to compare");
}

#[test]
fn a_mod_without_a_file_to_check_is_not_installed() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let cancel = Cancel::new();
    cancel.cancel(); // no network
    let folder = std::env::temp_dir().join(format!("reshade-nomod-{}", std::process::id()));
    for (files, why) in [
        (json!({}), "no direct download, but this game is 64-bit"),
        (json!({"32": "x"}), "has 32-bit, but this game is 64-bit"),
        (
            json!({"64": "https://eve.github.io/renodx/a.addon64"}),
            "not from a RenoDX author",
        ),
        (
            json!({"64": "https://mqhaji.github.io/renodx/a.addon64"}),
            "GitHub could not describe",
        ),
    ] {
        let wanted = json!({"name": "M", "files": files});
        let e = rt
            .block_on(download(&wanted, 64, &folder, &cancel))
            .unwrap_err();
        assert!(e.message().contains(why), "{e}");
    }
    assert!(!folder.exists());
}
