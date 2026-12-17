// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;

#[test]
fn a_wine_setting_is_added_and_taken_back() {
    let dir = std::env::temp_dir().join(format!("reshade-install-{}", std::process::id()));
    let reg = dir.join("pfx/user.reg");
    std::fs::create_dir_all(reg.parent().unwrap()).unwrap();
    let before =
        "WINE REGISTRY Version 2\n\n[Software\\\\Wine\\\\DllOverrides] 1\n\"x\"=\"native\"\n";
    std::fs::write(&reg, before).unwrap();
    let prefix = dir.to_string_lossy().into_owned();
    assert!(set_dll_override(&prefix, "game.exe", "opengl32").unwrap());
    let text = std::fs::read_to_string(&reg).unwrap();
    assert!(text.contains("[Software\\\\Wine\\\\AppDefaults\\\\game.exe\\\\DllOverrides] "));
    assert!(text.ends_with("\"opengl32\"=\"native,builtin\"\n"));
    assert!(!set_dll_override(&prefix, "game.exe", "opengl32").unwrap());
    assert!(set_dll_override(&prefix, "bad\"name.exe", "opengl32").is_err());
    remove_dll_override(&prefix, "game.exe", "opengl32").unwrap();
    assert_eq!(std::fs::read_to_string(&reg).unwrap(), before);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        launch_options("d3d9"),
        "WINEDLLOVERRIDES=\"d3dcompiler_47=n,b;d3d9=n,b\" %command%"
    );
}

#[cfg(unix)]
use dk::fs::fault;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Dir {
    /// A game with its own old compiler and an Engine.ini, and ReShade's files beside it.
    fn new() -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("reshade-game-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (name, data) in [
            ("game/game.exe", "x"),
            ("game/d3dcompiler_47.dll", "the game's own, too old"),
            ("cfg/Engine.ini", "[Core]\r\na=1\r\n"),
            ("src/dxgi.dll", "ReShade v1"),
            ("src/d3dcompiler_47.dll", "Microsoft's"),
            ("src/AutoHDR.addon64", "AutoHDR"),
        ] {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, data).unwrap();
        }
        Self(dir)
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn text(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().replace('\\', "/")
    }

    fn manifest(&self) -> Manifest {
        Manifest::open(self.at("settings/manifest.json"))
    }

    fn sources(&self) -> Vec<(String, String)> {
        ["dxgi.dll", COMPILER, "AutoHDR.addon64"]
            .map(|n| (n.to_owned(), self.text(&format!("src/{n}"))))
            .to_vec()
    }

    fn enable(&self, manifest: &mut Manifest) -> Result<(), Error> {
        let game = Game {
            appid: 70,
            name: "Game".into(),
            install_dir: self.text("game"),
            exe: None,
            nonsteam: false,
        };
        let setup = Setup {
            game: &game,
            exe: "game.exe",
            api: "dxgi",
            bits: 64,
            sources: self.sources(),
            shaders_dir: "/shaders",
            prefix: "",
            preset: Some(autohdr_preset()),
            hdr: true,
            settings: None,
            engine_ini: Some(EngineIni {
                path: self.text("cfg/Engine.ini"),
                values: json!({"Sys": {"r.HDR": "1"}}).as_object().unwrap().clone(),
            }),
            choices: json!({"autohdr": true}).as_object().unwrap().clone(),
        };
        enable(manifest, &setup)
    }

    fn files(&self, folder: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.at(folder))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n != INI) // made when missing, stays by design
            .collect();
        names.sort();
        names
    }

    fn assert_off(&self, at: &str) {
        assert_eq!(self.files("game"), [COMPILER, "game.exe"], "{at}");
        let compiler = std::fs::read_to_string(self.at("game/d3dcompiler_47.dll")).unwrap();
        assert_eq!(compiler, "the game's own, too old", "{at}");
        assert_eq!(self.files("cfg"), [ENGINE_INI], "{at}");
        let ini = std::fs::read_to_string(self.at("cfg/Engine.ini")).unwrap();
        assert_eq!(ini, "[Core]\r\na=1\r\n", "{at}");
        assert_eq!(mode_of(&self.at("cfg/Engine.ini")).unwrap(), 0o644, "{at}");
    }

    #[cfg(unix)]
    fn assert_on(&self, at: &str) {
        let on = [
            "AutoHDR.addon64",
            PRESET,
            COMPILER,
            "d3dcompiler_47.dll.deckyreshade-backup",
            "dxgi.dll",
            "game.exe",
        ];
        assert_eq!(self.files("game"), on, "{at}");
    }
}

/// The plugin killed or out of space at every step of a turn-on: the next start finds ReShade on with everything, or
/// the game as it was.
#[test]
#[cfg(unix)]
fn a_turn_on_cut_at_any_step_ends_on_or_off_never_between() {
    let dir = Dir::new();
    fault::record();
    dir.enable(&mut dir.manifest()).unwrap();
    let steps = fault::steps().len();
    fault::clear();
    dir.assert_on("no fault");
    let (mut on, mut off) = (0, 0);
    for step in 0..steps {
        for kill in [true, false] {
            let at = format!("step {step}, kill {kill}");
            let dir = Dir::new();
            let mut manifest = dir.manifest();
            match kill {
                true => fault::kill_at_step(step),
                false => fault::fail_at_step(step, fault::ENOSPC),
            }
            let answer = dir.enable(&mut manifest);
            fault::clear();
            if !kill {
                assert_eq!(answer.is_ok(), !manifest.entries.is_empty(), "{at}");
            }
            let mut next = dir.manifest();
            assert_eq!(next.problem, "", "{at}");
            finish(&mut next);
            match next.entries.is_empty() {
                true => dir.assert_off(&at),
                false => dir.assert_on(&at),
            }
            match next.entries.is_empty() {
                true => off += 1,
                false => on += 1,
            }
        }
    }
    assert!(on > 0 && off > 20, "on {on}, off {off}");
}

#[test]
fn turning_off_gives_the_game_back_and_keeps_what_was_there() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    assert_eq!(manifest.entries["70"]["autohdr"], true);
    assert_eq!(disable(&mut manifest, &json!(70)).unwrap(), [""; 0]);
    dir.assert_off("off");
    // the same DLL there before us is the user's
    std::fs::write(dir.at("game/dxgi.dll"), "ReShade v1").unwrap();
    dir.enable(&mut manifest).unwrap();
    assert!(manifest.entries["70"]["files"].get("dxgi.dll").is_none());
    dir.enable(&mut manifest).unwrap(); // also when turned on again
    assert_eq!(disable(&mut manifest, &json!(70)).unwrap(), ["dxgi.dll"]);
    assert!(dir.at("game/dxgi.dll").exists());
}

#[test]
fn a_new_build_names_the_games_it_could_not_reach() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    std::fs::write(dir.at("src/dxgi.dll"), "ReShade v2").unwrap();
    std::fs::rename(dir.at("game"), dir.at("out")).unwrap(); // its SD card is out
    let (updated, failed) = refresh(&mut manifest, |_| Ok(dir.sources()));
    assert_eq!(updated, 0);
    assert_eq!(failed, ["Game (its folder is not available)"]);
    std::fs::rename(dir.at("out"), dir.at("game")).unwrap();
    assert_eq!(refresh(&mut manifest, |_| Ok(dir.sources())), (1, vec![]));
    assert_eq!(refresh(&mut manifest, |_| Ok(dir.sources())), (0, vec![]));
    assert_eq!(
        std::fs::read(dir.at("game/dxgi.dll")).unwrap(),
        b"ReShade v2"
    );
    // the user's own since: left alone, and no failure
    std::fs::write(dir.at("game/dxgi.dll"), "theirs").unwrap();
    std::fs::write(dir.at("src/dxgi.dll"), "ReShade v3").unwrap();
    assert_eq!(refresh(&mut manifest, |_| Ok(dir.sources())), (0, vec![]));
    assert_eq!(std::fs::read(dir.at("game/dxgi.dll")).unwrap(), b"theirs");
}

#[test]
#[cfg(unix)]
fn a_new_build_cut_at_any_step_leaves_files_that_are_still_ours() {
    let old = || {
        let dir = Dir::new();
        dir.enable(&mut dir.manifest()).unwrap();
        std::fs::write(dir.at("src/dxgi.dll"), "ReShade v2").unwrap();
        dir
    };
    let dir = old();
    let mut manifest = dir.manifest();
    fault::record();
    assert_eq!(refresh(&mut manifest, |_| Ok(dir.sources())).0, 1);
    let steps = fault::steps().len();
    fault::clear();
    for step in 0..steps {
        let dir = old();
        let mut manifest = dir.manifest();
        fault::kill_at_step(step);
        refresh(&mut manifest, |_| Ok(dir.sources()));
        fault::clear();
        let mut next = dir.manifest();
        assert_eq!(finish(&mut next), [""; 0], "step {step}");
        dir.assert_on(&format!("step {step}"));
        if step % 2 == 0 {
            assert_eq!(refresh(&mut next, |_| Ok(dir.sources())).1, [""; 0]);
            let now = std::fs::read(dir.at("game/dxgi.dll")).unwrap();
            assert_eq!(now, b"ReShade v2", "step {step}");
        }
        assert_eq!(disable(&mut next, &json!(70)).unwrap(), [""; 0]);
        dir.assert_off(&format!("step {step}"));
    }
}

#[test]
#[cfg(unix)]
fn a_link_in_the_game_folder_is_replaced_and_its_file_left_alone() {
    let dir = Dir::new();
    let other = dir.at("other.dll");
    std::os::unix::fs::symlink(&other, dir.at("game/dxgi.dll")).unwrap(); // dangling
    std::os::unix::fs::symlink("/nowhere", dir.at("game/dxgi.dll.reshade-tmp")).unwrap();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    assert!(!other.exists() && !dir.at("game/dxgi.dll").is_symlink());
    finish(&mut manifest); // and 1.x's temp name goes
    dir.assert_on("link");
}

#[test]
fn two_entries_for_one_folder_share_its_files_until_the_last_is_off() {
    for (first, last) in [(70, 71), (71, 70)] {
        let dir = Dir::new();
        let mut manifest = dir.manifest();
        dir.enable(&mut manifest).unwrap();
        // a shortcut to the same executable
        let game = Game {
            appid: 71,
            name: "Shortcut".into(),
            install_dir: dir.text("game"),
            exe: None,
            nonsteam: true,
        };
        let setup = Setup {
            game: &game,
            exe: "game.exe",
            api: "dxgi",
            bits: 64,
            sources: dir.sources(),
            shaders_dir: "/shaders",
            prefix: "",
            preset: Some(autohdr_preset()),
            hdr: true,
            settings: None,
            engine_ini: None,
            choices: json!({"autohdr": true}).as_object().unwrap().clone(),
        };
        enable(&mut manifest, &setup).unwrap();
        let on = dir.files("game");
        // nothing left there is the user's
        assert_eq!(disable(&mut manifest, &json!(first)).unwrap(), [""; 0]);
        assert_eq!(dir.files("game"), on, "{first} off, {last} still on");
        let mut manifest = dir.manifest(); // what is on disk says the same
        assert_eq!(disable(&mut manifest, &json!(last)).unwrap(), [""; 0]);
        dir.assert_off(&format!("{first}, then {last} off"));
    }
}

#[test]
fn a_file_that_is_not_ours_stops_the_turn_on() {
    let dir = Dir::new();
    let dll = dir.at("game/dxgi.dll");
    std::fs::write(&dll, "another mod").unwrap();
    let mut manifest = dir.manifest();
    let e = dir.enable(&mut manifest).unwrap_err();
    assert!(e.message().contains("dxgi.dll already exists"), "{e}");
    assert!(manifest.entries.is_empty());
    assert_eq!(std::fs::read(&dll).unwrap(), b"another mod");
    std::fs::remove_file(&dll).unwrap();
    dir.assert_off("refused");
}

#[test]
fn files_the_user_changed_stay_when_the_game_is_turned_off() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    let changed = ["game/dxgi.dll", "game/ReShadePreset.ini", "cfg/Engine.ini"];
    for name in changed {
        chmod(&dir.at(name), 0o644).unwrap(); // Engine.ini is read-only
        std::fs::write(dir.at(name), "mine").unwrap();
    }
    let mut kept = disable(&mut manifest, &json!(70)).unwrap();
    kept.sort();
    assert_eq!(kept, [ENGINE_INI, PRESET, "dxgi.dll"]);
    for name in changed {
        assert_eq!(std::fs::read(dir.at(name)).unwrap(), b"mine", "{name}");
    }
    assert!(manifest.entries.is_empty());
}

#[test]
fn an_existing_reshade_ini_keeps_what_the_user_has() {
    let text = "[OVERLAY]\nEffectSearchPaths=no\n[general]\nEffectSearchPaths=C:\\mine\nx=1\n";
    let once = with_shader_paths(text, "/s");
    assert_eq!(
        once,
        "[OVERLAY]\nEffectSearchPaths=no\n[general]\nTextureSearchPaths=Z:\\s\\Textures\\**\n\
         EffectSearchPaths=C:\\mine,Z:\\s\\Shaders\\**\nx=1\n"
    );
    assert_eq!(with_shader_paths(&once, "/s"), once, "added once");
    let fresh = "[GENERAL]\nEffectSearchPaths=Z:\\s\\Shaders\\**\n";
    assert!(with_shader_paths("", "/s").starts_with(fresh));
    // AutoHDR's switch: changed in place, or added
    assert_eq!(
        with_hdr("[hdr]\nenablehdr = 0\nx=1\n[A]\n"),
        "[hdr]\nEnableHDR=1\nx=1\n[A]\n"
    );
    assert_eq!(with_hdr("[A]\na=1\n\n"), "[A]\na=1\n\n[HDR]\nEnableHDR=1\n");
}

#[test]
fn an_engine_ini_in_utf_16_is_read_and_written_as_such() {
    let dir = Dir::new();
    let ini = dir.at("cfg/Engine.ini");
    let original = encode("[Core]\r\nName=Zażółć\r\n", "utf-16");
    std::fs::write(&ini, &original).unwrap();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    assert_eq!(
        decode(&std::fs::read(&ini).unwrap(), "utf-16"),
        "[Core]\r\nName=Zażółć\r\n\r\n[Sys]\r\nr.HDR=1\r\n"
    );
    disable(&mut manifest, &json!(70)).unwrap();
    assert_eq!(std::fs::read(&ini).unwrap(), original);
}

#[test]
fn an_unreal_game_and_its_settings_are_found() {
    let dir = Dir::new();
    let make = |name: &str| std::fs::create_dir_all(dir.at(name)).unwrap();
    let root = dir.text("ue");
    assert_eq!(unreal_project(&root, "Proj/Binaries/Win64/P.exe"), "Proj");
    for folder in ["Engine", "Proj"] {
        make(&format!("ue/{folder}/Binaries"));
        make(&format!("ue/{folder}/Content"));
    }
    assert_eq!(unreal_project(&root, "P.exe"), "Proj");
    assert_eq!(unreal_project(&root, "Engine/Binaries/Win64/P.exe"), "Proj");
    make("ue/Other/Binaries");
    make("ue/Other/Content");
    assert_eq!(unreal_project(&root, "P.exe"), "", "two projects: unclear");

    let prefix = dir.text("pfx70");
    assert_eq!(engine_ini_path(&prefix, "Proj"), "");
    let config = "pfx/drive_c/users/steamuser/AppData/Local/Proj/Saved/Config";
    for platform in ["WindowsNoEditor", "Windows"] {
        make(&format!("pfx70/{config}/{platform}"));
        let want = format!("{prefix}/{config}/{platform}/Engine.ini");
        assert_eq!(engine_ini_path(&prefix, "Proj").replace('\\', "/"), want);
    }
}

/// An OpenGL game set up with a Wine setting in its prefix, in a library on a card.
#[cfg(unix)]
fn on_a_card() -> (dk::steam::fake::FakeSteam, PathBuf, Manifest) {
    let steam = dk::steam::fake::FakeSteam::new();
    let card = steam.library("card");
    let folder = steam.app(&card, 70, "Game", "Game");
    let dll = steam.home.join("src/opengl32.dll");
    steam.file(&folder.join("bin/game.exe"), b"x");
    steam.file(
        &card.join("steamapps/compatdata/70/pfx/user.reg"),
        b"WINE\n",
    );
    steam.file(&dll, b"ReShade");
    let game = crate::games::scan(&steam.root).remove(0);
    let prefix = wine_prefix(&game, &steam.root);
    assert_eq!(prefix, s(&card.join("steamapps/compatdata/70")));
    let mut manifest = Manifest::open(steam.home.join("manifest.json"));
    let setup = Setup {
        game: &game,
        exe: "bin/game.exe",
        api: "opengl32",
        bits: 64,
        sources: vec![("opengl32.dll".into(), s(&dll))],
        shaders_dir: "/shaders",
        prefix: &prefix,
        preset: None,
        hdr: false,
        settings: None,
        engine_ini: None,
        choices: Map::new(),
    };
    enable(&mut manifest, &setup).unwrap();
    (steam, card, manifest)
}

#[test]
#[cfg(unix)]
fn a_game_moved_to_another_library_is_followed_there() {
    let (steam, card, mut manifest) = on_a_card();
    let (from, to) = (card.join("steamapps"), steam.root.join("steamapps"));
    std::fs::create_dir_all(to.join("compatdata")).unwrap();
    for part in ["common/Game", "appmanifest_70.acf", "compatdata/70"] {
        std::fs::rename(from.join(part), to.join(part)).unwrap();
    }
    let games = crate::games::scan(&steam.root);
    let mut follow = || follow_moved(&mut manifest, &games, &steam.root).unwrap();
    assert_eq!(follow().len(), 1);
    assert_eq!(follow(), [""; 0]);
    let mut manifest = Manifest::open(steam.home.join("manifest.json"));
    assert_eq!(disable(&mut manifest, &json!(70)).unwrap(), [""; 0]);
    assert!(!to.join("common/Game/bin/opengl32.dll").exists());
    let reg = std::fs::read(to.join("compatdata/70/pfx/user.reg")).unwrap();
    assert_eq!(reg, b"WINE\n");
}

#[test]
#[cfg(unix)]
fn a_game_is_forgotten_when_uninstalled_not_when_its_card_is_out() {
    let (steam, card, mut manifest) = on_a_card();
    let out = steam.home.join("card-out");
    std::fs::rename(&card, &out).unwrap();
    let changed = follow_moved(&mut manifest, &[], &steam.root).unwrap();
    assert_eq!(changed, [""; 0]);
    assert!(manifest.entry("70").is_some());
    std::fs::rename(&out, &card).unwrap();
    std::fs::remove_dir_all(card.join("steamapps/common/Game")).unwrap();
    let changed = follow_moved(&mut manifest, &[], &steam.root).unwrap();
    assert_eq!(changed, ["Game is no longer installed"]);
    let saved = Manifest::open(steam.home.join("manifest.json"));
    assert!(saved.entries.is_empty());
    // the prefix Steam left behind has no setting of ours
    let reg = std::fs::read(card.join("steamapps/compatdata/70/pfx/user.reg")).unwrap();
    assert_eq!(reg, b"WINE\n");
}
