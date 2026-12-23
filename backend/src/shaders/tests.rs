// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;
use serde_json::json;

#[test]
fn a_package_id_is_its_name_in_plain_letters() {
    assert_eq!(package_id("SweetFX by CeeJay.dk"), "sweetfx-by-ceejay-dk");
    assert_eq!(package_id("qUINT by Marty McFly"), "quint-by-marty-mcfly");
}

#[test]
fn the_list_gives_the_packages_from_github() {
    // 1.1.0's parse_list of the same text; a package from anywhere but GitHub is left out
    let text = "[00]\nEnabled=1\nRequired=1\nPackageName=Std\nPackageDescription=d\n  more\n\
                InstallPath=.\\reshade-shaders\\Shaders\\Std\nTextureInstallPath=.\\reshade-shaders\\Textures\n\
                DownloadUrl=https://github.com/a/b/archive/main.zip\nEffectFiles=A.fx,B.fx\nDenyEffectFiles=B.fx\n\
                [01]\nPackageName=Bad\nDownloadUrl=http://evil/x.zip\n\
                [02]\nPackageName=Host\nDownloadUrl=https://evil/x.zip\n\
                [03]\nPackageName=Plain\nDownloadUrl=http://github.com/a/b/archive/main.zip\n";
    assert_eq!(
        json!(parse_list(text).unwrap()),
        json!([{"id": "std", "name": "Std", "description": "d\nmore",
                "url": "https://github.com/a/b/archive/main.zip", "default": true, "required": true,
                "shaders": "Std", "textures": "", "deny": ["b.fx"]}])
    );
}

#[test]
fn unpack_deduplicates_destinations_and_enforces_limits() {
    use std::io::Write as _;
    let dir = std::env::temp_dir().join(format!("reshade-unpack-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pkg = Package {
        name: "Std".into(),
        shaders: "Std".into(),
        ..Default::default()
    };

    let write_zip = |name: &str, entries: &[(&str, &[u8])]| {
        let path = dir.join(name);
        let mut w = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (entry, data) in entries {
            w.start_file(*entry, opts).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
        path
    };

    // Distinct archive entries mapping to the same destination must only be returned once.
    let dup = write_zip(
        "dup.zip",
        &[
            ("repo-main/Shaders/A.fx", b"first"),
            ("other-root/Shaders/A.fx", b"second"),
        ],
    );
    let out_dir = dir.join("out");
    let got = unpack_within(&dup, &out_dir, &pkg, 1024).unwrap();
    assert_eq!(got, vec!["Shaders/Std/A.fx"]);
    assert_eq!(
        std::fs::read(out_dir.join("Shaders/Std/A.fx")).unwrap(),
        b"second"
    );

    // Real decompressed bytes exceeding the limit must fail even if compressed size is tiny.
    let big = write_zip("big.zip", &[("repo-main/Shaders/Big.fx", &[b'x'; 256])]);
    let err = unpack_within(&big, &dir.join("out2"), &pkg, 64).unwrap_err();
    assert!(err.message().contains("size limit"), "{err}");

    // Exceeding MAX_MEMBERS must fail upfront.
    let many_path = dir.join("many.zip");
    {
        let mut w = zip::ZipWriter::new(std::fs::File::create(&many_path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        for i in 0..=MAX_MEMBERS {
            w.start_file(format!("repo-main/Shaders/f{i}.fx"), opts)
                .unwrap();
        }
        w.finish().unwrap();
    }
    let err = unpack_within(&many_path, &dir.join("out3"), &pkg, 1024).unwrap_err();
    assert!(err.message().contains("too many archive entries"), "{err}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn only_shaders_and_textures_leave_an_archive() {
    let pkg = Package {
        shaders: "Std".into(),
        deny: vec!["bad.fx".into()],
        ..Default::default()
    };
    for (member, want) in [
        ("r-main/Shaders/Sub/A.fx", Some("Shaders/Std/Sub/A.fx")),
        ("r-main/textures/T.PNG", Some("Textures/T.PNG")),
        ("r-main/Root.fxh", Some("Shaders/Std/Root.fxh")),
        ("r-main/Shaders/Bad.fx", None),
        ("r-main/Shaders/run.exe", None),
        ("r-main/Shaders/ReShade64.dll", None),
        ("r-main/Shaders/a.addon64", None),
        ("r-main/Shaders/../../../x.fx", None),
        ("r-main//x.fx", None),
        ("r-main/Shaders/C:\\x.fx", None),
        ("x.fx", None),
    ] {
        assert_eq!(destination(member, &pkg).as_deref(), want, "{member}");
    }
    assert_eq!(subfolder(".\\reshade\\Shaders\\..\\..\\x", "shaders"), "");
}

#[test]
fn removing_a_package_leaves_files_another_one_has() {
    let root = std::env::temp_dir().join(format!("reshade-shared-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("Shaders")).unwrap();
    let names = ["a.fx", "both.fxh", "b.fx"];
    for name in names {
        std::fs::write(root.join("Shaders").join(name), "x").unwrap();
    }
    let index = json!({"a": ["Shaders/a.fx", "Shaders/both.fxh"],
                       "b": ["Shaders/both.fxh", "Shaders/b.fx"]});
    save_index(&root, &super::Index::deserialize(&index).unwrap()).unwrap();
    let after = |id: &str| {
        remove(&root, id).unwrap();
        let files = names.map(|n| root.join("Shaders").join(n).exists());
        (installed(&root).join(" "), files)
    };
    assert_eq!(after("unknown"), ("a b".into(), [true, true, true]));
    assert_eq!(after("a"), ("b".into(), [false, true, true]));
    assert_eq!(after("b"), (String::new(), [false, false, false]));
    std::fs::remove_dir_all(&root).unwrap();
}

/// JSON that is whole but no index is damage too: the packages stay listed, so they can still be removed.
#[test]
fn a_damaged_index_comes_back_from_its_last_good_copy() {
    let good = json!({"a": ["Shaders/a.fx"], "b": []});
    for bad in [
        json!([]),
        json!({"a": "Shaders/a.fx"}),
        json!({"a": [1], "b": []}),
    ] {
        let dir = Scratch::new("damaged-index");
        save_index(&dir.0, &super::Index::deserialize(&good).unwrap()).unwrap();
        let path = dir.file("index.json", bad.to_string());
        assert_eq!(json!(load_index(&dir.0)), good, "{bad}");
        let there: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(there, good, "{bad}");
    }
}

#[test]
fn a_failed_package_download_changes_nothing() {
    let root = std::env::temp_dir().join(format!("reshade-nopkg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let index = json!({"a": ["Shaders/a.fx"]});
    save_index(&root, &super::Index::deserialize(&index).unwrap()).unwrap();
    let cancel = Cancel::new();
    cancel.cancel(); // no network
    let package = Package {
        id: "a".into(),
        name: "A".into(),
        url: "https://github.com/a/b/archive/main.zip".into(),
        ..Default::default()
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let e = rt.block_on(install(&root, &package, &cancel)).unwrap_err();
    assert_eq!(e.message(), "A could not be downloaded: cancelled.");
    assert!(!root.join(".a.part").exists());
    assert_eq!(json!(load_index(&root)), index);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_package_list_is_not_asked_for_while_the_plugin_stops() {
    assert_eq!(
        stopped(fetch_list).unwrap_err(),
        "Could not load the shader package list: cancelled."
    );
}

#[test]
fn empty_brackets_are_no_section() {
    assert!(Ini::parse("[]\na=1\n").is_none());
    assert!(Ini::parse("[s]\na=1\n[]\nb=2\n").is_none());
    let ini = Ini::parse("[s]\n[]=1\n").unwrap();
    assert_eq!(ini.sections.len(), 1);
    assert_eq!(ini.get(&ini.sections[0], "[]"), "1");
}

#[test]
fn an_updated_package_replaces_only_its_own_files() {
    use std::io::Write as _;
    let dir = Scratch::new("update-pkg");
    let (root, part) = (dir.0.join("root"), dir.0.join("part"));
    std::fs::create_dir(&root).unwrap();
    let put = |id: &str, files: &[(&str, &str)]| {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        for (name, data) in files {
            let options = zip::write::SimpleFileOptions::default();
            w.start_file(format!("repo-main/Shaders/{name}"), options)
                .unwrap();
            w.write_all(data.as_bytes()).unwrap();
        }
        let _ = std::fs::remove_dir_all(&part);
        let archive = dir.file("part/package.zip", w.finish().unwrap().into_inner());
        let package = Package {
            id: id.into(),
            name: "Pkg".into(),
            ..Default::default()
        };
        put_in_place(&root, &part, &archive, &package)
    };
    let state = || {
        let files = ["kept.fx", "old.fx", "both.fxh", "new.fx", "other.fx"];
        let read = |n| std::fs::read_to_string(root.join("Shaders").join(n)).unwrap_or_default();
        (files.map(read), json!(load_index(&root)))
    };
    put("a", &[("kept.fx", "1"), ("old.fx", "1"), ("both.fxh", "1")]).unwrap();
    put("b", &[("both.fxh", "b"), ("other.fx", "b")]).unwrap();
    let b = json!(["Shaders/both.fxh", "Shaders/other.fx"]);
    let before = state();
    assert_eq!(
        before,
        (
            ["1", "1", "b", "", "b"].map(str::to_owned),
            json!({"a": ["Shaders/both.fxh", "Shaders/kept.fx", "Shaders/old.fx"], "b": b})
        )
    );

    let e = put("a", &[("kept.fxh", "2"), ("both.fxh", "2")]).unwrap_err();
    assert_eq!(e.message(), "Pkg contains no effect files.");
    assert_eq!(state(), before);
    assert!(!root.join("Shaders/kept.fxh").exists());

    put("a", &[("new.fx", "2"), ("kept.fx", "2")]).unwrap();
    let unpacked = std::fs::read(part.join("unpacked.json")).unwrap();
    assert_eq!(unpacked.iter().filter(|b| **b == b'"').count(), 4); // both files, for a start after a cut
    assert_eq!(
        state(),
        (
            ["2", "", "b", "2", "b"].map(str::to_owned),
            json!({"a": ["Shaders/kept.fx", "Shaders/new.fx"], "b": b})
        )
    );
}

/// The power went while the files of an update were moved in: before the first, between two, after the last.
#[test]
fn an_install_cut_off_while_its_files_move_in_is_finished() {
    for moved in 0..=2 {
        let dir = Scratch::new("cut-pkg");
        let root = &dir.0;
        for (name, data) in [("old.fx", "1"), ("a.fx", "1")] {
            dir.file(&format!("Shaders/{name}"), data);
        }
        let new = ["Shaders/a.fx", "Shaders/Sub/b.fx"];
        for rel in new {
            dir.file(&format!(".one.part/files/{rel}"), "2");
        }
        let part = root.join(".one.part");
        let index = |files: &[&str]| {
            let index = json!({"one": files});
            save_index(root, &super::Index::deserialize(&index).unwrap()).unwrap();
        };
        // cut off while it was unpacked: the package stays as it was
        index(&["Shaders/a.fx", "Shaders/old.fx"]);
        finish(&part).unwrap();
        assert_eq!(std::fs::read(root.join("Shaders/a.fx")).unwrap(), b"1");

        dir.file(".one.part/unpacked.json", json!(new).to_string());
        if moved > 0 {
            index(&["Shaders/Sub/b.fx", "Shaders/a.fx", "Shaders/old.fx"]);
        }
        for rel in &new[..moved] {
            std::fs::create_dir_all(under(root, rel).parent().unwrap()).unwrap();
            std::fs::rename(under(&part.join("files"), rel), under(root, rel)).unwrap();
        }
        finish(&part).unwrap();
        for rel in new {
            let there = std::fs::read(under(root, rel)).unwrap();
            assert_eq!(there, b"2", "{rel}, {moved} moved before");
        }
        assert!(!root.join("Shaders/old.fx").exists(), "{moved}");
        let want = json!({"one": ["Shaders/Sub/b.fx", "Shaders/a.fx"]});
        assert_eq!(json!(load_index(root)), want, "{moved}");
    }
}

/// A start could not finish the install and left its folder; then the package is turned off.
#[test]
fn a_package_turned_off_does_not_come_back_at_a_start() {
    for listed in [json!({}), json!({"one": ["Shaders/a.fx"]})] {
        let dir = Scratch::new("left-part");
        let root = &dir.0;
        save_index(root, &super::Index::deserialize(&listed).unwrap()).unwrap();
        for name in ["files/Shaders/a.fx", "files/Shaders/b.fx"] {
            dir.file(&format!(".one.part/{name}"), "2");
        }
        let files = json!(["Shaders/a.fx", "Shaders/b.fx"]).to_string();
        dir.file(".one.part/unpacked.json", files);
        remove(root, "one").unwrap();
        assert!(!root.join(".one.part").exists(), "{listed}");
        finish(&root.join(".one.part")).unwrap();
        assert!(installed(root).is_empty(), "{listed}");
        assert!(!root.join("Shaders/a.fx").exists(), "{listed}");
    }
}

// ---- generated files ----

use crate::tests::{Scratch, any_json, cases, stopped};
use proptest::collection::vec;
use proptest::option;
use proptest::prelude::*;
use proptest::sample::{Index, select};

/// The start of an address, and whether it is one of GitHub's over HTTPS.
fn origin() -> impl Strategy<Value = (&'static str, bool)> {
    select(vec![
        ("https://github.com/", true),
        ("https://codeload.github.com/", true),
        ("HTTPS://GitHub.COM/", true),
        ("https://github.com:443/", true),
        ("http://github.com/", false),
        ("ftp://github.com/", false),
        ("//github.com/", false),
        ("https:/github.com/", false),
        ("github.com/", false),
        ("", false),
        ("https://", false),
        ("https:///github.com/", false),
        ("https://github.com.evil.example/", false),
        ("https://evil-github.com/", false),
        ("https://raw.github.com/", false),
        ("https://github.com@evil.example/", false),
        ("https://github.com:x@evil.example/", false),
        ("https://evil.example/https://github.com/", false),
        ("https://evil.example?@github.com/", false),
        ("https://evil.example#@github.com/", false),
    ])
}

fn on_github(url: &str) -> bool {
    static ON_GITHUB: LazyLock<Regex> = LazyLock::new(|| {
        let host = r"(?is)\Ahttps://([^/?#]*@)?(codeload\.)?github\.com(:[^/?#]*)?([/?#].*)?\z";
        Regex::new(host).unwrap()
    });
    ON_GITHUB.is_match(&url.replace(['\t', '\r', '\n'], ""))
}

/// A path that stays in the folder it is put in, on Linux and on Windows.
fn stays_inside(path: &str) -> bool {
    path.split('/')
        .all(|p| !matches!(p, "" | "." | "..") && !p.contains(['\\', ':', '\0']))
}

fn folder() -> impl Strategy<Value = &'static str> {
    select(vec![
        "Shaders",
        "shaders",
        "TEXTURES",
        "Textures",
        "Sub",
        "zażółć",
        "..",
        ".",
        "",
        "C:",
        "a\\..\\b",
        "n\0",
    ])
}

/// An archive entry's name: some to keep, most with folders or files of any kind.
fn member() -> impl Strategy<Value = String> {
    let file = select(vec![
        "A.fx",
        "b.FXH",
        "ż.hlsl",
        "T.png",
        "Bad.fx",
        "run.exe",
        "ReShade64.dll",
        "x.addon64",
        "a.fx.exe",
        "fx",
        "",
        "..\\..\\x.fx",
        "C:x.fx",
        "..",
    ]);
    let good = (
        select(vec!["Shaders", "textures", "Sub"]),
        select(vec!["A.fx", "b.FXH", "T.png"]),
    );
    prop_oneof![
        1 => good.prop_map(|(d, f)| format!("repo-main/{d}/{f}")),
        2 => (vec(folder(), 0..5), file).prop_map(|(p, f)| [&p[..], &[f]].concat().join("/")),
    ]
}

fn package() -> impl Strategy<Value = Package> {
    let path = || vec(folder(), 0..5).prop_map(|p| p.join("\\"));
    (path(), path()).prop_map(|(s, t)| Package {
        name: "P".into(),
        shaders: subfolder(&s, "shaders"),
        textures: subfolder(&t, "textures"),
        deny: vec!["bad.fx".into()],
        ..Default::default()
    })
}

/// An archive with these entries, each holding its own name.
fn zipped(members: &[String]) -> Vec<u8> {
    use std::io::Write as _;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for name in members {
        let options = zip::write::SimpleFileOptions::default();
        w.start_file(name.as_str(), options).unwrap();
        w.write_all(name.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut files = vec![];
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match entry.path() {
            path if path.is_dir() => files.extend(files_in(&path)),
            path => files.push(path),
        }
    }
    files
}

proptest! {
    #![proptest_config(cases(256))]

    #[test]
    fn only_github_packages_are_listed_whatever_stands_between_them(
        packages in vec(
            (origin(), "[a-z0-9/._-]{0,12}", "[A-Za-z0-9 .]{0,8}", any::<[bool; 2]>()),
            0..8,
        ),
    ) {
        let (mut text, mut want) = (String::from("; the list\n\n"), vec![]);
        for (i, ((origin, good), path, name, [on, comment])) in packages.iter().enumerate() {
            let url = format!("{origin}{path}");
            text += &format!("[{i:02}]\nEnabled={}\nPackageName=P{i} {name}\n", u8::from(*on));
            text += if *comment { "# DownloadUrl=https://github.com/other\n" } else { "" };
            text += &format!("InstallPath=.\\reshade-shaders\\Shaders\\P{i}\nDownloadUrl={url}\n\n");
            if *good {
                let name = format!("P{i} {name}").trim().to_owned();
                want.push((name, url, *on, format!("P{i}")));
            }
        }
        match super::parse_list(&text) {
            Ok(found) => {
                let found: Vec<_> = found
                    .into_iter()
                    .map(|p| (p.name, p.url, p.default, p.shaders))
                    .collect();
                prop_assert_eq!(found, want);
            }
            Err(e) => prop_assert!(want.is_empty() && e.message().contains("empty"), "{e}"),
        }
    }

    #[test]
    fn any_list_gives_only_safe_packages(
        parts in vec(prop_oneof![
            4 => select(vec![
                "[a]", "[b", "[DEFAULT]", "\n", "\n", "\n", " ", "=", ":", "PackageName=", "DownloadUrl=",
                "InstallPath=", "TextureInstallPath=", "DenyEffectFiles=", "Shaders\\", "textures/", "..\\",
                "A.fx,", "#", ";", "\r", "\u{1f}",
            ]).prop_map(str::to_owned),
            2 => origin().prop_map(|o| o.0.to_owned()),
            1 => "\\PC{0,4}",
        ], 0..40),
        origin in origin(),
    ) {
        let text = format!("[p]\nPackageName=N\nDownloadUrl={}{}", origin.0, parts.concat());
        for p in super::parse_list(&text).unwrap_or_default() {
            prop_assert!(on_github(&p.url), "{:?}", p);
            let id = &p.id; // a folder's name
            let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
            prop_assert!((1..=64).contains(&id.len()) && id.bytes().all(plain), "{:?}", p);
            for folder in [&p.shaders, &p.textures] {
                prop_assert!(folder.is_empty() || stays_inside(folder), "{:?}", p);
            }
        }
    }

    #[test]
    fn an_ini_gives_the_values_written(
        sections in vec(
            vec(
                (
                    "[A-Za-z]{0,5}( [a-z]{1,3})?",
                    " ?[=:] ?",
                    r"[A-Za-z0-9ż][A-Za-z0-9ż =:;#,.\\]{0,12}",
                    option::of("[a-z0-9=:.]{1,8}"),
                ),
                0..4,
            ),
            0..4,
        ),
    ) {
        let mut text = String::new();
        for (i, options) in sections.iter().enumerate() {
            text += &format!("[s{i}]\n");
            for (o, (key, is, value, more)) in options.iter().enumerate() {
                text += &format!("k{o}{key}{is}{value}\n");
                if let Some(more) = more {
                    text += &format!("  ; a comment\n\t{more}\n");
                }
            }
        }
        let ini = Ini::parse(&text).unwrap();
        prop_assert_eq!(ini.sections.len(), sections.len());
        for (found, options) in ini.sections.iter().zip(&sections) {
            prop_assert_eq!(found.len(), options.len());
            for (o, (key, _, value, more)) in options.iter().enumerate() {
                let mut want = value.trim_end().to_owned();
                if let Some(more) = more {
                    want += &format!("\n{more}");
                }
                prop_assert_eq!(ini.get(found, &format!("k{o}{key}")), want, "{}", text);
            }
        }
        let outside = format!("k=1\n{text}");
        prop_assert!(Ini::parse(&outside).is_none(), "a value outside any section");
    }

    #[test]
    fn an_archive_entry_goes_into_the_shared_folders_or_nowhere(
        member in member(),
        package in package(),
    ) {
        if let Some(to) = destination(&member, &package) {
            let lower = to.to_lowercase();
            prop_assert!(stays_inside(&to), "{to}");
            prop_assert!(to.starts_with("Shaders/") || to.starts_with("Textures/"), "{to}");
            prop_assert!(KEEP.iter().any(|k| lower.ends_with(k)), "{to}");
            prop_assert!(!lower.ends_with("/bad.fx"), "{to}");
        } else {
            prop_assert!(!member.starts_with("repo-main/"), "{member}");
        }
        let long = format!("r/{}/a.fx", "x".repeat(129));
        prop_assert_eq!(destination(&long, &package), None);
    }
}

proptest! {
    #![proptest_config(cases(64))]

    #[test]
    fn an_archive_unpacks_only_into_its_folder(
        members in proptest::collection::btree_set(member(), 0..8),
        package in package(),
        at in any::<Index>(),
        byte in any::<u8>(),
    ) {
        let members: Vec<String> = members.into_iter().collect();
        let dir = Scratch::new("archive");
        let files = dir.0.join("in/files");
        let data = zipped(&members);
        // the result, and how many files are anywhere else
        let unpacked = |data: &[u8]| {
            let _ = std::fs::remove_dir_all(dir.0.join("in"));
            let archive = dir.file("in/package.zip", data);
            let result = unpack(&archive, &files, &package);
            let mut outside = files_in(&dir.0);
            outside.retain(|f| *f != archive && !f.starts_with(&files));
            (result, outside.len())
        };
        let (result, outside) = unpacked(&data);
        let mut want = vec![];
        for to in members.iter().filter_map(|m| destination(m, &package)) {
            if !want.contains(&to) {
                want.push(to);
            }
        }
        prop_assert_eq!((result.unwrap(), outside), (want.clone(), 0));
        for to in &want {
            let member = std::fs::read_to_string(under(&files, to)).unwrap();
            let from = destination(&member, &package).map(|d| d.to_lowercase());
            prop_assert_eq!(from, Some(to.to_lowercase())); // Windows ignores case
        }
        let at = at.index(data.len());
        let (result, outside) = unpacked(&data[..at]);
        prop_assert!(result.is_err() && outside == 0, "cut to {at} bytes");
        let mut bad = data;
        bad[at] = byte;
        let (result, outside) = unpacked(&bad);
        prop_assert!(outside == 0, "{result:?}");
    }

    #[test]
    fn the_index_is_read_back_and_never_deletes_outside(
        index in vec(
            (
                "[a-z0-9-]{1,8}",
                vec(vec(select(vec!["..", "", ".", "Shaders", "ż"]), 0..4), 0..3),
            ),
            1..4,
        ),
        bad in any_json(),
        cut in any::<Index>(),
    ) {
        let dir = Scratch::new("index");
        let root = dir.0.join("a/b/root");
        let outside = ["a/b/keep.fx", "a/keep.fx", "keep.fx"].map(|f| dir.file(f, "x"));
        std::fs::create_dir_all(&root).unwrap();
        let path = |f: Vec<&str>| [&f[..], &["keep.fx"]].concat().join("/");
        let index: super::Index = index
            .into_iter()
            .map(|(id, files)| (id, files.into_iter().map(path).collect()))
            .collect();
        save_index(&root, &index).unwrap();
        prop_assert_eq!(&load_index(&root), &index);
        for id in index.keys() {
            remove(&root, id).unwrap();
        }
        prop_assert!(installed(&root).is_empty() && outside.iter().all(|f| f.is_file()));
        // damaged, with no good copy: no packages, the file left for later
        let whole = json!(index).to_string().into_bytes();
        let one_bad = json!({"good": ["Shaders/a.fx"], "bad": [[bad]]}).to_string();
        for data in [&whole[..cut.index(whole.len())], one_bad.as_bytes()] {
            let path = dir.file("other/index.json", data);
            prop_assert!(load_index(&dir.0.join("other")).is_empty());
            prop_assert!(std::fs::read(path).unwrap() == data);
        }
    }
}
