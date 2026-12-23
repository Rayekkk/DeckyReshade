// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;
use serde_json::json;

#[test]
fn names_are_reduced_for_matching() {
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

fn published([author, repo, tag, file]: [&str; 4]) -> Source {
    Source {
        author: author.into(),
        repo: repo.into(),
        tag: tag.into(),
        file: file.into(),
    }
}

fn ini(values: Value) -> IniValues {
    serde_json::from_value(values).unwrap()
}

#[test]
fn only_vouched_sources_are_trusted() {
    let github = "https://github.com/mqhaji/renodx/releases/download/snapshot/renodx-x.addon64";
    let pages = "https://clshortfuse.github.io/renodx/renodx-y.addon64";
    assert!(source(github).is_some());
    assert_eq!(host(Some(&pages.into())), "github.com/clshortfuse");
    let want = published(["clshortfuse", "renodx", "snapshot", "renodx-y.addon64"]);
    assert_eq!(source(pages), Some(want));
    assert_eq!(source("https://evil.example/x"), None);
    assert_eq!(host(Some(&"https://evil.example/x".into())), "");
    assert_eq!(host(None), "");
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
        .map(|m| m.name.replace(" (Unreal Engine Extended)", "+"))
        .collect();
    // Unity's file is from an unknown account: none of its games is listed
    assert_eq!(
        names,
        [
            "Alpha", "Beta", "Gamma", "Delta+", "Epsilon+", "Zeta+", "Eta+"
        ]
    );
    let bits = |i: usize| -> Vec<&String> { mods[i].files.keys().collect() };
    assert_eq!(bits(0), ["64", "32"]);
    assert_eq!(mods[0].note, "Set HDR on");
    assert!(bits(1).is_empty());
    assert_eq!(
        mods[1].page,
        "https://eve.github.io/renodx/renodx-beta.addon64"
    );
    assert_eq!(mods[2].page, "https://www.nexusmods.com/g/1");
    assert_eq!(
        [0, 1, 2].map(|i| mods[i].status.as_str()),
        ["working", "wip", "other"]
    );
    // an engine mod's games are by the account its file is from
    assert_eq!(
        [0, 1, 2, 3].map(|i| mods[i].maintainer.as_str()),
        ["Ann", "Eve", "Bob", "mqhaji"]
    );
    // engine mods: installable only when working and without steps done by hand
    assert_eq!([3, 4, 5, 6].map(|i| bits(i).len()), [1, 1, 0, 0]);
    assert_eq!(mods[3].engine_ini, engine_ini_all());
    assert_eq!(
        mods[4].engine_ini,
        ini(json!({"SystemSettings": {"r.AllowHDR": "1"}}))
    );
    let path_off = ini(json!({"renodx": {"Set_Path": "0"}}));
    let settings = [3, 4, 5, 6].map(|i| mods[i].settings == path_off);
    assert_eq!(settings, [true, true, false, true]);

    assert!(parse("another page").is_err());
    let empty = parse("# Mods\n# List\nno table").unwrap_err();
    assert!(empty.message().contains("empty"), "{empty}");
}

#[test]
fn games_of_several_engine_sections_are_grouped_by_engine() {
    let section = |engine: &str, file: &str, games: [&str; 2]| {
        let [a, b] = games.map(|g| format!("| {g} | :white_check_mark: | |\n"));
        format!(
            "### {engine}\n[Snapshot](https://mqhaji.github.io/renodx/{file}.addon64)\n\n\
             | Name | Status | Notes |\n| :--- | :--- | :--- |\n{a}{b}"
        )
    };
    let text = [
        "\n## Multi-Game Mods\n".to_owned(),
        section("Unity Engine", "unity", ["Zeta", "Alpha"]),
        section("Unreal Engine", "ue", ["Delta", "Beta"]),
        section("Unity Engine", "unity2", ["Gamma", "Eta"]),
    ]
    .concat();
    let mods = engine_mods(&text);
    let seen: Vec<_> = mods
        .iter()
        .map(|m| {
            let file = m.files["64"].rsplit('/').next();
            (m.name.as_str(), m.engine.as_deref().unwrap(), file.unwrap())
        })
        .collect();
    // engines in the order of ENGINES, the games of each in the wiki's
    assert_eq!(
        seen,
        [
            ("Delta (Unreal Engine)", "Unreal Engine", "ue.addon64"),
            ("Beta (Unreal Engine)", "Unreal Engine", "ue.addon64"),
            ("Zeta (Unity Engine)", "Unity Engine", "unity.addon64"),
            ("Alpha (Unity Engine)", "Unity Engine", "unity.addon64"),
            ("Gamma (Unity Engine)", "Unity Engine", "unity2.addon64"),
            ("Eta (Unity Engine)", "Unity Engine", "unity2.addon64"),
        ]
    );
}

/// A mod as a saved list has it, its files unchecked.
fn one(m: Value) -> Mod {
    serde_json::from_value(m).unwrap()
}

#[test]
fn a_game_gets_the_mod_that_can_be_installed() {
    let mods = [
        json!({"name": "God of War", "files": {}}),
        json!({"name": "God of War (2018)", "files": {"64": "x"}}),
        json!({"name": "Hades", "files": {}}),
        json!({"name": "™", "files": {"64": "x"}}),
    ]
    .map(one);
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
        let wanted = one(json!({"name": "M", "files": files}));
        let e = rt
            .block_on(download(&wanted, 64, &folder, &cancel))
            .unwrap_err();
        assert!(e.message().contains(why), "{e}");
    }
    assert!(!folder.exists());
}

#[test]
fn only_a_file_github_vouches_for_is_accepted() {
    let text = |s: &str| s.to_owned();
    let found = published(["MqHaji", "renodx", "snapshot", "a.addon64"]);
    let address = "https://github.com/mqhaji/RenoDX/releases/download/snapshot/a.addon64";
    let good = json!({"name": "a.addon64", "digest": format!("sha256:{}", "AB".repeat(32)),
                      "size": 5, "state": "uploaded", "browser_download_url": address});
    let with = |key: &str, value: Value| {
        let mut asset = good.clone();
        asset[key] = value;
        asset
    };
    let read = |assets: Value| {
        let answer = described(json!({"assets": assets}).to_string().as_bytes(), &found);
        answer.map_err(|e| e.message().to_owned())
    };
    let accepted = |size: i64| Ok((text(address), size as u64, "ab".repeat(32)));

    let other = with("name", json!("b.addon64"));
    assert_eq!(read(json!([other, good])), accepted(5));
    let largest = with("size", json!(MAX_ADDON));
    assert_eq!(read(json!([largest])), accepted(MAX_ADDON));

    let too_large = read(json!([with("size", json!(MAX_ADDON + 1))])).unwrap_err();
    assert!(too_large.contains("more than the 256 MB"), "{too_large}");
    for assets in [
        json!([]),
        json!([other]),
        json!([good, good]),
        json!([with("digest", Value::Null)]),
        json!([with("digest", json!("ab".repeat(32)))]),
        json!([with("digest", json!(format!("sha256:{}", "ab".repeat(31))))]),
        json!([with("size", json!(0))]),
        json!([with("size", json!(-5))]),
        json!([with("size", json!(5.0))]),
        json!([with("size", json!("5"))]),
        json!([with("size", json!(true))]),
        json!([with("state", json!("new"))]),
        json!([with(
            "browser_download_url",
            json!(address.replace("a.addon", "b.addon"))
        )]),
    ] {
        let e = read(assets.clone()).unwrap_err();
        assert!(e.contains("with a SHA-256 from GitHub"), "{assets}: {e}");
    }
    for answer in ["", "[]"] {
        let e = described(answer.as_bytes(), &found).unwrap_err();
        assert!(e.message().contains("unreadable"), "{e}");
    }
}

#[test]
fn a_kept_mod_needs_the_right_sum_and_bitness() {
    let dir = Scratch::new("kept-mod");
    let path = dir.file("a.addon64", crate::games::tests::pe(64, &[]));
    let sum = dk::fs::sha256_file(&path).unwrap();
    assert!(is_current(&path, &sum, 64));
    assert!(!is_current(&path, &sum, 32));
    assert!(!is_current(&path, &"0".repeat(64), 64));
    assert!(!is_current(&dir.0.join("none"), &sum, 64));
}

#[test]
fn a_release_tag_is_quoted_for_the_address() {
    assert_eq!(quote("Az09_.-~"), "Az09_.-~");
    assert_eq!(quote("v1 +/?#é"), "v1%20%2B%2F%3F%23%C3%A9");
}

#[test]
fn engine_ini_has_every_value_unless_the_note_names_some() {
    let all = json!({
        "SystemSettings": {
            "r.AllowHDR": "1",
            "r.HDR.EnableHDROutput": "1",
            "r.HDR.Display.OutputDevice": "3",
            "r.HDR.Display.ColorGamut": "2",
            "r.HDR.UI.CompositeMode": "1",
        },
        "/Script/Engine.RendererSettings": {"r.LUT.UpdateEveryFrame": "1"},
    });
    assert_eq!(engine_ini("Engine.ini"), ini(all));
    assert_eq!(
        engine_ini("Only add r.LUT.UpdateEveryFrame=1"),
        ini(json!({"/Script/Engine.RendererSettings": {"r.LUT.UpdateEveryFrame": "1"}}))
    );
}

#[test]
fn nothing_is_asked_while_the_plugin_stops() {
    assert_eq!(
        stopped(fetch_list).unwrap_err(),
        "Could not load the RenoDX mod list: cancelled."
    );
    let found = source("https://mqhaji.github.io/renodx/a.addon64").unwrap();
    assert_eq!(
        stopped(async |c| asset(&found, c).await).unwrap_err(),
        "GitHub could not describe the RenoDX release of mqhaji: cancelled."
    );
}

// ---- generated lists ----

use crate::tests::{Scratch, any_json, cases, stopped};
use proptest::collection::vec;
use proptest::option;
use proptest::prelude::*;
use proptest::sample::{Index as At, select};

/// An address up to the file's name, and whether a known author publishes there.
fn place() -> impl Strategy<Value = (&'static str, bool)> {
    select(vec![
        ("https://mqhaji.github.io/renodx/", true),
        ("https://ClShortFuse.github.io/renodx/", true),
        (
            "https://github.com/mqhaji/renodx/releases/download/snapshot/",
            true,
        ),
        (
            "https://github.com/Toru77/my.repo/releases/download/v1.0/",
            true,
        ),
        ("https://eve.github.io/renodx/", false),
        ("https://mqhaji-eve.github.io/renodx/", false),
        ("https://mqhaji.github.io.evil.example/renodx/", false),
        ("https://mqhaji.github.io@evil.example/renodx/", false),
        ("https://evil.example/mqhaji.github.io/renodx/", false),
        (
            "https://evil.example/?https://mqhaji.github.io/renodx/",
            false,
        ),
        ("https://mqhaji.github.io/renodx/deeper/", false),
        (
            "https://github.com/eve/renodx/releases/download/snapshot/",
            false,
        ),
        (
            "https://github.com/eve/mqhaji/releases/download/snapshot/",
            false,
        ),
        ("https://github.com/mqhaji/renodx/raw/main/", false),
        (
            "https://github.com.evil.example/mqhaji/renodx/releases/download/snapshot/",
            false,
        ),
    ])
}

/// Every file offered is named for its bitness and is in the GitHub space of an account in AUTHORS.
fn vouched(m: &Mod) -> bool {
    m.files.iter().all(|(bits, url)| {
        let (host, path) = url
            .strip_prefix("https://")
            .unwrap()
            .split_once('/')
            .unwrap();
        let account = match host {
            "github.com" => path.split('/').next(),
            _ => host.strip_suffix(".github.io"),
        };
        account.is_some_and(|a| AUTHORS.contains(&a.to_lowercase().as_str()))
            && url.ends_with(&format!(".addon{bits}"))
    })
}

#[derive(Clone, Debug)]
struct Row {
    name: String,
    /// (address, from a known author, 64-bit)
    links: Vec<((&'static str, bool), bool)>,
    nexus: bool,
    /// (the cell, what it means)
    status: (&'static str, &'static str),
    /// a line before this one that is no mod
    junk: Option<String>,
}

fn row() -> impl Strategy<Value = Row> {
    let status = select(vec![
        (":white_check_mark:", "working"),
        ("[✅](# \"HDR on\")", "working"),
        (":construction:", "wip"),
        ("Broken", "other"),
        ("", "other"),
    ]);
    let links = vec((place(), any::<bool>()), 0..4);
    let junk = r"\| [a-z]{0,5} \| x \||\|{0,9}|[a-z(\[]{0,9}|\| *\| a \| b \| c \|";
    let name = "[A-Za-z0-9 :'é™()-]{0,12}";
    (name, links, any::<bool>(), status, option::of(junk)).prop_map(
        |(name, links, nexus, status, junk)| Row {
            name,
            links,
            nexus,
            status,
            junk,
        },
    )
}

fn bits(wide: bool) -> &'static str {
    if wide { "64" } else { "32" }
}

/// The wiki page with these rows, then the engine-wide mods.
fn wiki(rows: &[Row], engines: &str) -> String {
    let mut text = "# Mods\n# List\n| Name | Maintainer | Links | Status |\n".to_owned();
    text += "| :--- | :--- | :--- | :--- |\n";
    for (i, row) in rows.iter().enumerate() {
        if let Some(junk) = &row.junk {
            text += &format!("{junk}\n");
        }
        let mut links = String::new();
        for (n, ((place, _), wide)) in row.links.iter().enumerate() {
            let file = format!("{place}renodx-{n}.addon{}", bits(*wide));
            links += &format!("[![S](https://img.shields.io/s)]({file}) ");
        }
        if row.nexus {
            links += "[![Nexus](https://img.shields.io/n)](https://www.nexusmods.com/g/1)";
        }
        let (name, status) = (&row.name, row.status.0);
        text += &format!("| [G{i} {name}](https://store/x) | Ann | {links} | {status} |\n");
    }
    text + "## Multi-Game Mods\n" + engines + "# After\n"
}

proptest! {
    #![proptest_config(cases(128))]

    #[test]
    fn a_list_offers_every_file_of_known_authors_and_no_other(
        rows in vec(row(), 1..6),
        cut in any::<At>(),
    ) {
        let text = wiki(&rows, "");
        let mods = super::parse(&text).unwrap();
        prop_assert!(mods.iter().all(vouched));
        prop_assert_eq!(mods.len(), rows.len());
        for (i, (m, row)) in mods.iter().zip(&rows).enumerate() {
            let name = format!("G{i} {}", row.name);
            prop_assert_eq!(&m.name, name.trim());
            prop_assert_eq!(&m.status, row.status.1);
            let url = |n: usize| {
                let ((place, _), wide) = row.links[n];
                format!("{place}renodx-{n}.addon{}", bits(wide))
            };
            let mut files = IndexMap::new();
            for (n, ((_, known), wide)) in row.links.iter().enumerate() {
                if *known {
                    files.insert(bits(*wide).to_owned(), url(n));
                }
            }
            prop_assert_eq!(&m.files, &files);
            // an unknown author's file is a link to open, never one to install
            let foreign = row.links.iter().position(|l| !l.0.1).map(url);
            let page = match row.nexus {
                true => "https://www.nexusmods.com/g/1".into(),
                false => foreign.unwrap_or_default(),
            };
            prop_assert_eq!(&m.page, &page);
        }
        // cut off: the rows before the last one left are the same
        let cut = text.floor_char_boundary(cut.index(text.len()));
        if let Ok(found) = super::parse(&text[..cut]) {
            prop_assert!(found.iter().all(vouched));
            let before = found.len() - 1;
            prop_assert_eq!(&found[..before], &mods[..before]);
        }
    }

    #[test]
    fn an_engine_mod_is_offered_only_from_a_known_author(
        (place, known) in place(),
        engine in select(ENGINES.to_vec()),
        values in vec(("[A-Z][A-Za-z.]{0,8}[a-z]", "[0-9]{1,3}"), 1..4),
        by_hand in select(vec!["", " Join the Discord", " DLSS off"]),
        working in any::<bool>(),
    ) {
        let cvars: Vec<String> = values.iter().map(|(k, v)| format!("`r.{k}={v}`")).collect();
        let note = format!("Engine.ini. Only add {}{by_hand}", cvars.join(", "));
        let status = if working { ":white_check_mark:" } else { ":construction:" };
        let section = format!(
            "### {engine}\n[S]({place}renodx-e.addon64)\n\n| Name | Status | Notes |\n\
             | :--- | :--- | :--- |\n| Plain | {status} | |\n| Delta | {status} | {note} |\n"
        );
        let status = ("", "");
        let listed = Row { name: "x".into(), links: vec![], nexus: false, status, junk: None };
        let mods = super::parse(&wiki(&[listed], &section)).unwrap();
        prop_assert_eq!(mods.len(), if known { 3 } else { 1 });
        prop_assert!(mods.iter().all(vouched));
        if known {
            let offered = |i: usize| !mods[i].files.is_empty();
            prop_assert_eq!(offered(1), working);
            // only Unreal Engine Extended's Engine.ini is set for the user
            let extended = engine == ENGINES[0];
            prop_assert_eq!(offered(2), working && extended && by_hand.is_empty());
            let keys = values.into_iter().map(|(k, v)| (format!("r.{k}"), v)).collect();
            let want = IndexMap::from([("SystemSettings".to_owned(), keys)]);
            let want = if extended { want } else { IniValues::new() };
            prop_assert_eq!(&mods[2].engine_ini, &want);
        }
    }

    #[test]
    fn any_page_offers_only_files_of_known_authors(
        parts in vec(prop_oneof![
            6 => select(vec![
                "|", "|", "\n|", "\n", "[a](", "(", ")", "](", " ", "a", "İ", "x.addon64", "x.addon32",
                ":white_check_mark:", "✅", "(# \"", "\")", "<", ">", "`", "\n## ", "\n# ", "\n### ",
                "Unreal Engine Extended", "\n## Multi-Game Mods", "Engine.ini", "Only add", "r.A=1",
                "https://",
            ]).prop_map(str::to_owned),
            3 => place().prop_map(|p| p.0.to_owned()),
            1 => "\\PC{0,4}",
        ], 0..80),
    ) {
        let text = format!("\n# List\n| a | b | c | d |\n{}", parts.concat());
        for m in super::parse(&text).unwrap_or_default() {
            prop_assert!(vouched(&m) && !m.name.is_empty(), "{:?}", m);
        }
        prop_assert!(super::parse(&parts.concat()).unwrap_or_default().iter().all(vouched));
    }

    /// The saved list can hold any JSON.
    #[test]
    fn a_game_finds_its_mod_in_any_saved_list(
        before in vec(any_json(), 0..3),
        name in "[A-Za-z0-9é ]{0,12}[a-z]",
        after in vec(any_json(), 0..3),
        other in any::<String>(),
    ) {
        let file = "https://mqhaji.github.io/renodx/a.addon64";
        let ours = json!({"name": format!("{name} (DX11)"), "files": {"64": file, "32": "x"}});
        let mods = saved(&Value::Array([before, vec![ours], after].concat()));
        let tables = index(&mods);
        prop_assert!(find(&name, &mods, &tables).is_some());
        for wanted in [&name, &other] {
            let keys = [key(wanted), base_key(wanted)];
            let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
            prop_assert!(keys.iter().all(|k| k.bytes().all(plain)), "{keys:?}");
            if let Some(i) = find(wanted, &mods, &tables) {
                let found = &mods[i].name;
                prop_assert!(keys.contains(&key(found)) || keys.contains(&base_key(found)));
            }
        }
        prop_assert!(mods.iter().all(vouched));
    }
}
