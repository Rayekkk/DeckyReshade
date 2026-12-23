// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;

fn s(path: &Path) -> String {
    paths::text(path)
}

fn ini_values(values: Value) -> IniValues {
    serde_json::from_value(values).unwrap()
}

/// The choices of a game without a RenoDX mod.
fn choices(autohdr: bool) -> Choices {
    Choices {
        autohdr,
        ..Default::default()
    }
}

#[test]
fn a_wine_setting_is_added_and_taken_back() {
    let dir = std::env::temp_dir().join(format!("reshade-install-{}", std::process::id()));
    let reg = dir.join("pfx/user.reg");
    std::fs::create_dir_all(reg.parent().unwrap()).unwrap();
    let before =
        "WINE REGISTRY Version 2\n\n[Software\\\\Wine\\\\DllOverrides] 1\n\"x\"=\"native\"\n";
    std::fs::write(&reg, before).unwrap();
    let prefix = dir.to_string_lossy().into_owned();
    assert!(set_dll_override(&prefix, "game.exe", "opengl32", || Ok(())).unwrap());
    let text = std::fs::read_to_string(&reg).unwrap();
    assert!(text.contains("[Software\\\\Wine\\\\AppDefaults\\\\game.exe\\\\DllOverrides] "));
    assert!(text.ends_with("\"opengl32\"=\"native,builtin\"\n"));
    assert!(!set_dll_override(&prefix, "game.exe", "opengl32", || Ok(())).unwrap());
    assert!(set_dll_override(&prefix, "bad\"name.exe", "opengl32", || Ok(())).is_err());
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

    fn sources(&self) -> Sources {
        ["dxgi.dll", COMPILER, "AutoHDR.addon64"]
            .map(|n| (n.to_owned(), self.at("src").join(n)))
            .to_vec()
    }

    fn game(&self, appid: u64, folder: &str) -> Game {
        Game {
            appid,
            name: "Game".into(),
            install_dir: self.text(folder),
            exe: None,
            nonsteam: false,
        }
    }

    fn enable(&self, manifest: &mut Manifest) -> Result<(), Error> {
        self.enable_as(manifest, &self.game(70, "game"), |_| {})
    }

    /// `change`: what differs from the usual setup.
    fn enable_as<'a>(
        &self,
        manifest: &mut Manifest,
        game: &'a Game,
        change: impl FnOnce(&mut Setup<'a>),
    ) -> Result<(), Error> {
        enable(manifest, &self.setup(game, change))
    }

    fn setup<'a>(&self, game: &'a Game, change: impl FnOnce(&mut Setup<'a>)) -> Setup<'a> {
        let mut setup = Setup {
            game,
            exe: "game.exe",
            api: "dxgi",
            bits: 64,
            sources: self.sources(),
            shaders_dir: "/shaders",
            prefix: "",
            preset: Some(autohdr_preset()),
            settings: IniValues::new(),
            engine_ini: Some(EngineIni {
                path: self.text("cfg/Engine.ini"),
                values: ini_values(json!({"Sys": {"r.HDR": "1"}})),
            }),
            replace: false,
            choices: choices(true),
        };
        change(&mut setup);
        setup
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.at(name)).unwrap()
    }

    /// Removes a file, also a read-only one.
    fn remove(&self, name: &str) {
        chmod(&self.at(name), 0o644).unwrap();
        std::fs::remove_file(self.at(name)).unwrap();
    }

    fn write(&self, name: &str, data: &str) {
        if self.at(name).exists() {
            self.remove(name);
        }
        std::fs::write(self.at(name), data).unwrap();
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
    assert!(manifest.entries[&70].choices.autohdr);
    assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0]);
    dir.assert_off("off");
    // the same DLL there before us is the user's
    std::fs::write(dir.at("game/dxgi.dll"), "ReShade v1").unwrap();
    dir.enable(&mut manifest).unwrap();
    assert!(manifest.entries[&70].files.get("dxgi.dll").is_none());
    dir.enable(&mut manifest).unwrap(); // also when turned on again
    assert_eq!(disable(&mut manifest, 70).unwrap(), ["dxgi.dll"]);
    assert!(dir.at("game/dxgi.dll").exists());
}

#[test]
fn a_new_build_names_the_games_it_could_not_reach() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    std::fs::write(dir.at("src/dxgi.dll"), "ReShade v2").unwrap();
    std::fs::rename(dir.at("game"), dir.at("out")).unwrap(); // its SD card is out
    let refreshed = |updated, failed: &[&str], left: &[&str]| Refreshed {
        updated,
        failed: failed.iter().map(|&f| f.into()).collect(),
        left: left.iter().map(|&l| l.into()).collect(),
    };
    let done = refresh(&mut manifest, |_| Ok(dir.sources()));
    let out = refreshed(0, &["Game (its folder is not available)"], &[]);
    assert_eq!(done, out);
    std::fs::rename(dir.at("out"), dir.at("game")).unwrap();
    let done = refresh(&mut manifest, |_| Ok(dir.sources()));
    assert_eq!(done, refreshed(1, &[], &[]));
    let done = refresh(&mut manifest, |_| Ok(dir.sources()));
    assert_eq!(done, refreshed(0, &[], &[]));
    assert_eq!(
        std::fs::read(dir.at("game/dxgi.dll")).unwrap(),
        b"ReShade v2"
    );
    // the user's own since: left alone, and said
    std::fs::write(dir.at("game/dxgi.dll"), "theirs").unwrap();
    std::fs::write(dir.at("src/dxgi.dll"), "ReShade v3").unwrap();
    let done = refresh(&mut manifest, |_| Ok(dir.sources()));
    assert_eq!(done, refreshed(0, &[], &["Game"]));
    assert_eq!(std::fs::read(dir.at("game/dxgi.dll")).unwrap(), b"theirs");
    // also when the switch goes back to the build recorded for it
    dir.write("src/dxgi.dll", "ReShade v2");
    let done = refresh(&mut manifest, |_| Ok(dir.sources()));
    assert_eq!(done, refreshed(0, &[], &["Game"]));
    // the rest of the game's files are still brought up to date
    std::fs::write(dir.at("src/AutoHDR.addon64"), "AutoHDR 2").unwrap();
    let done = refresh(&mut manifest, |_| Ok(dir.sources()));
    assert_eq!(done, refreshed(1, &[], &["Game"]));
    // deleted: nothing of anyone's in the way
    dir.remove("game/dxgi.dll");
    let done = refresh(&mut manifest, |_| Ok(dir.sources()));
    assert_eq!(done, refreshed(0, &[], &[]));
}

#[cfg(unix)]
const SETTING: &str = "\"dxgi\"=\"native,builtin\"";
#[cfg(unix)]
const NO_WINE_SETTING: &str = "WINE REGISTRY Version 2\n\n[Software\\\\Other] 1\n\"a\"=\"b\"\n";

/// The start after a cut-off turn-on: `finish` can clean up, or something runs in the prefix, or the game's folder is not
/// there.
#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq)]
enum Start {
    Clean,
    Busy,
    NoFolder,
}

/// The same for a game with a Wine setting, cut off at every step: what the plugin added goes, the same setting of the
/// user's stays. When the next start could not clean up, turning the game on again makes the setting if it is missing.
#[cfg(unix)]
fn cut_a_wine_setting(registry: &str, was_on: bool) {
    use crate::tests::Running;
    let ready = || {
        let dir = Dir::new();
        std::fs::create_dir_all(dir.at("prefix/pfx")).unwrap();
        dir.write("prefix/pfx/user.reg", registry);
        if was_on {
            dir.enable(&mut dir.manifest()).unwrap();
        }
        dir
    };
    let turn_on = |dir: &Dir, manifest: &mut Manifest| {
        let prefix = dir.text("prefix");
        enable(
            manifest,
            &Setup {
                prefix: &prefix,
                ..dir.setup(&dir.game(70, "game"), |_| {})
            },
        )
    };
    let dir = ready();
    fault::record();
    turn_on(&dir, &mut dir.manifest()).unwrap();
    let steps = fault::steps().len();
    fault::clear();
    assert!(dir.read("prefix/pfx/user.reg").contains(SETTING));
    for step in 0..steps {
        for (kill, start) in [
            (true, Start::Clean),
            (true, Start::Busy),
            (true, Start::NoFolder),
            (false, Start::Clean),
        ] {
            let at = format!("step {step}, kill {kill}, {start:?}");
            let dir = ready();
            let mut manifest = dir.manifest();
            match kill {
                true => fault::kill_at_step(step),
                false => fault::fail_at_step(step, fault::ENOSPC),
            }
            let _ = turn_on(&dir, &mut manifest);
            fault::clear();
            if was_on && !kill {
                let on = |m: &Manifest| m.entries.get(&70).is_some_and(|e| e.enabled_at.is_some());
                assert!(on(&manifest), "{at}: a game that was on stays on");
            }
            let mut next = dir.manifest();
            assert_eq!(next.problem, "", "{at}");
            let game = match start {
                Start::Clean => None,
                Start::Busy => Some(Running::new("sh", ("WINEPREFIX", &dir.text("prefix")))),
                Start::NoFolder => {
                    std::fs::rename(dir.at("game"), dir.at("card out")).unwrap();
                    None
                }
            };
            finish(&mut next);
            drop(game);
            if start == Start::NoFolder {
                std::fs::rename(dir.at("card out"), dir.at("game")).unwrap();
            }
            if start != Start::Clean {
                turn_on(&dir, &mut next).unwrap();
                let set = dir.read("prefix/pfx/user.reg").contains(SETTING);
                assert!(set, "{at}: on without its Wine setting");
                finish(&mut next); // the start after that, which takes out the temp files
            }
            match next.entries.get(&70) {
                None => dir.assert_off(&at),
                Some(entry) => {
                    dir.assert_on(&at);
                    let set = dir.read("prefix/pfx/user.reg") != registry;
                    assert_eq!(entry.wine.is_some(), set, "{at}");
                }
            }
            let _ = disable(&mut next, 70);
            assert_eq!(dir.read("prefix/pfx/user.reg"), registry, "{at}");
            assert_eq!(dir.files("prefix/pfx"), [REGISTRY], "{at}");
        }
    }
}

#[test]
#[cfg(unix)]
fn a_wine_setting_cut_in_a_game_that_was_off() {
    cut_a_wine_setting(NO_WINE_SETTING, false);
}

#[test]
#[cfg(unix)]
fn a_wine_setting_cut_in_a_game_that_was_on() {
    cut_a_wine_setting(NO_WINE_SETTING, true);
}

#[test]
#[cfg(unix)]
fn a_wine_setting_of_the_users_is_there_after_any_cut() {
    let users = format!("{NO_WINE_SETTING}\n{} 1\n{SETTING}\n", section("game.exe"));
    cut_a_wine_setting(&users, false);
}

/// A new build that did not get into a folder two entries share: whichever is turned off first, the last one takes our
/// older DLL out and puts the other ReShade back.
#[test]
#[cfg(unix)]
fn a_new_build_cut_in_a_shared_folder_leaves_nothing_of_ours() {
    let ready = || {
        let dir = Dir::new();
        dir.write("game/dxgi.dll", ANOTHER);
        let mut manifest = dir.manifest();
        replace(&dir, &mut manifest).unwrap();
        shortcut(&dir, &mut manifest, false).unwrap();
        dir.write("src/dxgi.dll", "ReShade v2");
        dir
    };
    let dir = ready();
    fault::record();
    assert_eq!(
        refresh(&mut dir.manifest(), |_| Ok(dir.sources())).updated,
        1
    );
    let steps = fault::steps().len();
    fault::clear();
    for step in 0..steps {
        for kill in [true, false] {
            for order in [[70, 71], [71, 70]] {
                let at = format!("step {step}, kill {kill}, {order:?}");
                let dir = ready();
                match kill {
                    true => fault::kill_at_step(step),
                    false => fault::fail_at_step(step, fault::ENOSPC),
                }
                refresh(&mut dir.manifest(), |_| Ok(dir.sources()));
                fault::clear();
                let mut manifest = dir.manifest();
                finish(&mut manifest);
                for appid in order {
                    assert_eq!(disable(&mut manifest, appid).unwrap(), [""; 0], "{at}");
                }
                assert_eq!(dir.read("game/dxgi.dll"), ANOTHER, "{at}");
                assert!(!dir.at(ANOTHER_BACKUP).exists(), "{at}");
            }
        }
    }
}

#[test]
fn a_dll_that_was_there_before_us_is_named_once_the_build_is_newer() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.write("game/dxgi.dll", "ReShade v1");
    dir.enable(&mut manifest).unwrap();
    let left = |m: &mut Manifest| refresh(m, |_| Ok(dir.sources())).left;
    assert_eq!(left(&mut manifest), [""; 0]);
    dir.write("src/dxgi.dll", "ReShade v2");
    assert_eq!(left(&mut manifest), ["Game"]);
    assert_eq!(dir.read("game/dxgi.dll"), "ReShade v1");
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
    assert_eq!(refresh(&mut manifest, |_| Ok(dir.sources())).updated, 1);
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
            assert_eq!(refresh(&mut next, |_| Ok(dir.sources())).failed, [""; 0]);
            let now = std::fs::read(dir.at("game/dxgi.dll")).unwrap();
            assert_eq!(now, b"ReShade v2", "step {step}");
        }
        assert_eq!(disable(&mut next, 70).unwrap(), [""; 0]);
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
            settings: IniValues::new(),
            engine_ini: None,
            replace: false,
            choices: choices(true),
        };
        enable(&mut manifest, &setup).unwrap();
        let on = dir.files("game");
        // nothing left there is the user's
        assert_eq!(disable(&mut manifest, first).unwrap(), [""; 0]);
        assert_eq!(dir.files("game"), on, "{first} off, {last} still on");
        let mut manifest = dir.manifest(); // what is on disk says the same
        assert_eq!(disable(&mut manifest, last).unwrap(), [""; 0]);
        dir.assert_off(&format!("{first}, then {last} off"));
    }
}

/// Two games over one folder that holds a DLL of the user's with the very bytes of ours, and a list damaged in one of
/// them: with a good copy both are turned off as ever, without one nothing in the folder is touched.
#[test]
fn a_damaged_list_never_costs_the_user_a_file() {
    for (field, bad) in [
        ("files", json!(null)),
        ("files", json!({"dxgi.dll": 5})),
        ("target_dir", json!(5)),
        ("backups", json!([])),
        ("bits", json!("64")),
    ] {
        for (damaged, copy) in [(70, true), (71, true), (70, false), (71, false)] {
            let at = format!("{field}: {bad} in {damaged}, copy {copy}");
            let dir = Dir::new();
            dir.write("game/dxgi.dll", "ReShade v1");
            let mut manifest = dir.manifest();
            dir.enable(&mut manifest).unwrap();
            let shortcut = dir.game(71, "game");
            dir.enable_as(&mut manifest, &shortcut, |s| s.engine_ini = None)
                .unwrap();
            let own = "dxgi.dll".to_owned();
            let theirs = |e: &Entry| e.theirs.contains(&own) && !e.files.contains_key(&own);
            assert!(manifest.entries.values().all(theirs));
            let list = dir.at("settings/manifest.json");
            let mut games: Value = serde_json::from_slice(&std::fs::read(&list).unwrap()).unwrap();
            games[damaged.to_string()][field] = bad.clone();
            std::fs::write(&list, games.to_string()).unwrap();
            if !copy {
                std::fs::remove_file(dir.at("settings/manifest.json.last-good")).unwrap();
            }
            let on = dir.files("game");
            let mut manifest = dir.manifest();
            assert_eq!(manifest.problem.is_empty(), copy, "{at}");
            finish(&mut manifest);
            for appid in [70, 71] {
                let _ = disable(&mut manifest, appid);
            }
            assert_eq!(dir.read("game/dxgi.dll"), "ReShade v1", "{at}");
            match copy {
                true => {
                    let left = [COMPILER, "dxgi.dll", "game.exe"];
                    assert_eq!(dir.files("game"), left, "{at}");
                    let compiler = dir.read("game/d3dcompiler_47.dll");
                    assert_eq!(compiler, "the game's own, too old", "{at}");
                    assert_eq!(dir.read("cfg/Engine.ini"), "[Core]\r\na=1\r\n", "{at}");
                }
                false => {
                    assert_eq!(dir.files("game"), on, "{at}");
                    let now = std::fs::read_to_string(&list).unwrap();
                    assert_eq!(now, games.to_string(), "{at}");
                }
            }
        }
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

const ANOTHER: &str = "crosire's ReShade version '5.9.2.1758' (64-bit)";
const ANOTHER_BACKUP: &str = "game/dxgi.dll.deckyreshade-backup";

/// Turned on with another ReShade to be set aside.
fn replace(dir: &Dir, manifest: &mut Manifest) -> Result<(), Error> {
    dir.enable_as(manifest, &dir.game(70, "game"), |s| s.replace = true)
}

#[test]
fn another_reshade_is_set_aside_when_asked_and_comes_back() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.write("game/dxgi.dll", ANOTHER);
    let e = dir.enable(&mut manifest).unwrap_err();
    assert!(e.message().contains("did not put there"), "{e}");
    assert!(manifest.entries.is_empty());
    assert_eq!(dir.read("game/dxgi.dll"), ANOTHER);

    for was_on in [false, true] {
        if was_on {
            dir.remove("game/dxgi.dll");
            dir.enable(&mut manifest).unwrap();
            dir.write("game/dxgi.dll", ANOTHER);
        }
        replace(&dir, &mut manifest).unwrap();
        assert_eq!(dir.read("game/dxgi.dll"), "ReShade v1");
        assert_eq!(dir.read(ANOTHER_BACKUP), ANOTHER);
        // ours from here on: a new build reaches it
        dir.write("src/dxgi.dll", "ReShade v2");
        assert_eq!(refresh(&mut manifest, |_| Ok(dir.sources())).updated, 1);
        dir.write("src/dxgi.dll", "ReShade v1");
        assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0]);
        assert_eq!(dir.read("game/dxgi.dll"), ANOTHER);
        assert!(!dir.at(ANOTHER_BACKUP).exists());
    }
}

#[test]
fn replacing_takes_no_other_mods_file() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.write("game/dxgi.dll", "another mod, for ReShade");
    let e = replace(&dir, &mut manifest).unwrap_err();
    assert!(e.message().contains("leaving it alone"), "{e}");
    // only the DLL that loads ReShade: an add-on naming it is not one
    dir.remove("game/dxgi.dll");
    dir.write("game/AutoHDR.addon64", ANOTHER);
    let e = replace(&dir, &mut manifest).unwrap_err();
    assert!(
        e.message().contains("AutoHDR.addon64 already exists"),
        "{e}"
    );
    dir.remove("game/AutoHDR.addon64");
    // a copy set aside earlier that is another file: both stay, and the game stays on
    dir.enable(&mut manifest).unwrap();
    dir.write("game/dxgi.dll", ANOTHER);
    dir.write(ANOTHER_BACKUP, "an older one");
    let e = replace(&dir, &mut manifest).unwrap_err();
    assert!(e.message().contains("leaving both alone"), "{e}");
    assert_eq!(dir.read("game/dxgi.dll"), ANOTHER);
    assert_eq!(dir.read(ANOTHER_BACKUP), "an older one");
    assert!(manifest.entries[&70].enabled_at.is_some());
}

#[test]
fn a_dll_that_was_there_before_us_is_replaced_too() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.write("src/dxgi.dll", ANOTHER);
    dir.write("game/dxgi.dll", ANOTHER);
    dir.enable(&mut manifest).unwrap();
    dir.write("src/dxgi.dll", "ReShade v2");
    replace(&dir, &mut manifest).unwrap();
    assert_eq!(dir.read("game/dxgi.dll"), "ReShade v2");
    assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0]);
    assert_eq!(dir.read("game/dxgi.dll"), ANOTHER);
}

#[test]
#[cfg(unix)]
fn a_link_to_another_reshade_comes_back_as_a_link() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.write("cfg/mod.dll", ANOTHER);
    let dll = dir.at("game/dxgi.dll");
    std::os::unix::fs::symlink("../cfg/mod.dll", &dll).unwrap();
    replace(&dir, &mut manifest).unwrap();
    assert_eq!(dir.read("cfg/mod.dll"), ANOTHER);
    assert!(!dll.is_symlink());
    disable(&mut manifest, 70).unwrap();
    assert_eq!(
        std::fs::read_link(&dll).unwrap(),
        Path::new("../cfg/mod.dll")
    );
}

#[test]
fn another_reshade_comes_back_after_the_last_entry_of_its_folder() {
    for (first, last) in [(70, 71), (71, 70)] {
        let dir = Dir::new();
        let mut manifest = dir.manifest();
        dir.enable(&mut manifest).unwrap();
        let shortcut = dir.game(71, "game");
        dir.enable_as(&mut manifest, &shortcut, |s| s.engine_ini = None)
            .unwrap();
        // replaced in one of them, with a newer build than the other one knows
        dir.write("game/dxgi.dll", ANOTHER);
        dir.write("src/dxgi.dll", "ReShade v2");
        replace(&dir, &mut manifest).unwrap();
        assert_eq!(disable(&mut manifest, first).unwrap(), [""; 0]);
        assert_eq!(dir.read("game/dxgi.dll"), "ReShade v2", "{first} off");
        assert_eq!(disable(&mut manifest, last).unwrap(), [""; 0]);
        assert_eq!(dir.read("game/dxgi.dll"), ANOTHER, "{last} off");
        assert!(!dir.at(ANOTHER_BACKUP).exists());
    }
}

/// A shortcut to the same executable, set up too.
fn shortcut(dir: &Dir, manifest: &mut Manifest, replace: bool) -> Result<(), Error> {
    dir.enable_as(manifest, &dir.game(71, "game"), |s| {
        s.engine_ini = None;
        s.replace = replace;
    })
}

#[test]
fn another_reshade_replaced_in_both_entries_comes_back() {
    for (first, last) in [(70, 71), (71, 70)] {
        let dir = Dir::new();
        let mut manifest = dir.manifest();
        dir.write("game/dxgi.dll", ANOTHER);
        replace(&dir, &mut manifest).unwrap();
        shortcut(&dir, &mut manifest, false).unwrap();
        dir.write("game/dxgi.dll", ANOTHER); // put in again by its tool
        dir.write("src/dxgi.dll", "ReShade v2");
        assert_eq!(refresh(&mut manifest, |_| Ok(dir.sources())).left.len(), 2);
        shortcut(&dir, &mut manifest, true).unwrap();
        for appid in [first, last] {
            assert_eq!(disable(&mut manifest, appid).unwrap(), [""; 0]);
        }
        assert_eq!(dir.read("game/dxgi.dll"), ANOTHER);
        assert!(!dir.at(ANOTHER_BACKUP).exists());
    }
}

/// A game set up already changes to another API of the same program.
fn change_api(
    dir: &Dir,
    manifest: &mut Manifest,
    appid: u64,
    api: &'static str,
) -> Result<(), Error> {
    let game = dir.game(appid, "game");
    let setup = dir.setup(&game, |s| {
        s.api = api;
        s.sources[0].0 = format!("{api}.dll");
        if appid != 70 {
            s.engine_ini = None;
        }
    });
    set_up_again(manifest, &setup, &dir.at("src/dxgi.dll"))
}

#[test]
fn a_reshade_set_aside_survives_changes_of_api_in_a_shared_folder() {
    for both in [false, true] {
        for changes in [
            &[(70, "d3d11")][..],
            &[(71, "d3d11")],
            &[(70, "d3d11"), (71, "d3d11")],
            &[(70, "d3d11"), (71, "d3d9")],
            &[(70, "d3d11"), (70, "dxgi")],
            &[(70, "d3d11"), (71, "d3d9"), (71, "dxgi")],
        ] {
            for (first, last) in [(70, 71), (71, 70)] {
                let at = format!("both {both}, {changes:?}, {first} off first");
                let dir = Dir::new();
                let mut manifest = dir.manifest();
                dir.write("game/dxgi.dll", ANOTHER);
                replace(&dir, &mut manifest).unwrap();
                shortcut(&dir, &mut manifest, false).unwrap();
                if both {
                    dir.write("game/dxgi.dll", ANOTHER); // put in again by its tool
                    shortcut(&dir, &mut manifest, true).unwrap();
                }
                for (appid, api) in changes {
                    change_api(&dir, &mut manifest, *appid, api).unwrap();
                    assert_eq!(dir.read(ANOTHER_BACKUP), ANOTHER, "{at}");
                }
                for appid in [first, last] {
                    for entry in manifest.entries.values() {
                        let dll = format!("game/{}.dll", entry.api);
                        assert_eq!(dir.read(&dll), "ReShade v1", "{at}");
                    }
                    manifest = dir.manifest(); // what is on disk says the same
                    assert_eq!(disable(&mut manifest, appid).unwrap(), [""; 0], "{at}");
                    if appid == first {
                        // not beside the other's, whatever its API
                        assert_eq!(dir.read(ANOTHER_BACKUP), ANOTHER, "{at}");
                    }
                }
                assert_eq!(dir.read("game/dxgi.dll"), ANOTHER, "{at}");
                dir.remove("game/dxgi.dll");
                dir.assert_off(&at);
            }
        }
    }
}

#[test]
fn files_set_aside_come_back_in_a_folder_with_programs_of_both_bitnesses() {
    for (first, last) in [(70, 71), (71, 70)] {
        let at = format!("{first} off first");
        let dir = Dir::new();
        let mut manifest = dir.manifest();
        dir.write("game/dxgi.dll", ANOTHER);
        dir.write("src/d3dcompiler_47.dll", "vs_5_1, 64-bit");
        replace(&dir, &mut manifest).unwrap();
        dir.write("src/d3d9.dll", "ReShade, 32-bit");
        dir.enable_as(&mut manifest, &dir.game(71, "game"), |s| {
            (s.bits, s.api, s.engine_ini) = (32, "d3d9", None);
            s.sources = vec![("d3d9.dll".into(), dir.at("src/d3d9.dll"))];
        })
        .unwrap();
        assert_eq!(disable(&mut manifest, first).unwrap(), [""; 0]);
        assert_eq!(dir.read(ANOTHER_BACKUP), ANOTHER, "{at}");
        // the other one does not use our compiler: the game's own is back with the program it was set aside for
        let (dll, text, compiler) = match last {
            70 => ("game/dxgi.dll", "ReShade v1", "vs_5_1, 64-bit"),
            _ => (
                "game/d3d9.dll",
                "ReShade, 32-bit",
                "the game's own, too old",
            ),
        };
        assert_eq!(dir.read(dll), text, "{at}");
        assert_eq!(dir.read("game/d3dcompiler_47.dll"), compiler, "{at}");
        assert_eq!(dir.at("game/dxgi.dll").exists(), last == 70, "{at}");
        let mut manifest = dir.manifest(); // what is on disk says the same
        assert_eq!(disable(&mut manifest, last).unwrap(), [""; 0]);
        assert_eq!(dir.read("game/dxgi.dll"), ANOTHER, "{at}");
        dir.remove("game/dxgi.dll");
        dir.assert_off(&at);
    }
}

#[test]
fn a_file_set_aside_comes_back_when_ours_is_missing_also_beside_another_entry() {
    for (name, theirs) in [("dxgi.dll", ANOTHER), (COMPILER, "the game's own, too old")] {
        // after a change of API the files are the other entry's
        for changed in [false, true] {
            let at = format!("{name}, changed {changed}");
            let dir = Dir::new();
            let mut manifest = dir.manifest();
            dir.write("game/dxgi.dll", ANOTHER);
            replace(&dir, &mut manifest).unwrap();
            shortcut(&dir, &mut manifest, false).unwrap();
            if changed {
                change_api(&dir, &mut manifest, 70, "d3d11").unwrap();
            }
            dir.remove(&format!("game/{name}"));
            assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0], "{at}");
            assert_eq!(dir.read(&format!("game/{name}")), theirs, "{at}");
            disable(&mut manifest, 71).unwrap();
            assert_eq!(dir.read("game/dxgi.dll"), ANOTHER, "{at}");
            dir.remove("game/dxgi.dll");
            dir.assert_off(&at);
        }
    }
}

/// Killed or out of space at every step of a change of API, alone in the folder and beside a shortcut's entry: no file
/// is lost, and theirs is never beside ours while the game is on.
#[test]
#[cfg(unix)]
fn a_change_of_api_cut_at_any_step_loses_no_file() {
    for shared in [false, true] {
        let ready = || {
            let dir = Dir::new();
            let mut manifest = dir.manifest();
            dir.write("game/dxgi.dll", ANOTHER);
            replace(&dir, &mut manifest).unwrap();
            if shared {
                shortcut(&dir, &mut manifest, false).unwrap();
            }
            dir
        };
        let dir = ready();
        fault::record();
        change_api(&dir, &mut dir.manifest(), 70, "d3d11").unwrap();
        let steps = fault::steps().len();
        fault::clear();
        assert!(steps > 5, "{steps}");
        for step in 0..steps {
            for kill in [true, false] {
                let at = format!("shared {shared}, step {step}, kill {kill}");
                let dir = ready();
                let mut manifest = dir.manifest();
                match kill {
                    true => fault::kill_at_step(step),
                    false => fault::fail_at_step(step, fault::ENOSPC),
                }
                let answer = change_api(&dir, &mut manifest, 70, "d3d11");
                fault::clear();
                if !kill {
                    assert_eq!(answer.is_ok(), manifest.entries.contains_key(&70), "{at}");
                }
                let mut next = dir.manifest();
                assert_eq!(next.problem, "", "{at}");
                finish(&mut next);
                assert_eq!(next.entries.contains_key(&71), shared, "{at}");
                let aside = dir.at(ANOTHER_BACKUP).exists();
                assert_eq!(aside, !next.entries.is_empty(), "{at}");
                let kept = if aside {
                    ANOTHER_BACKUP
                } else {
                    "game/dxgi.dll"
                };
                assert_eq!(dir.read(kept), ANOTHER, "{at}");
                for appid in [70, 71] {
                    disable(&mut next, appid).unwrap();
                }
                assert_eq!(dir.read("game/dxgi.dll"), ANOTHER, "{at}");
                dir.remove("game/dxgi.dll");
                dir.assert_off(&at);
            }
        }
    }
}

#[test]
fn our_older_build_is_ours_for_the_folders_other_entry_too() {
    for (first, last) in [(70, 71), (71, 70)] {
        let dir = Dir::new();
        let mut manifest = dir.manifest();
        dir.write("src/dxgi.dll", ANOTHER);
        dir.enable(&mut manifest).unwrap();
        std::fs::rename(dir.at("game"), dir.at("out")).unwrap(); // its SD card is out during a switch
        dir.write("src/dxgi.dll", "ReShade v2");
        assert_eq!(refresh(&mut manifest, |_| Ok(dir.sources())).updated, 0);
        std::fs::rename(dir.at("out"), dir.at("game")).unwrap();
        let there = of_folder(&manifest, &dir.text("game"));
        assert!(others(&dir.text("game"), None, &there, &dir.at("src/dxgi.dll")).is_empty());
        shortcut(&dir, &mut manifest, false).unwrap();
        assert_eq!(dir.read("game/dxgi.dll"), "ReShade v2");
        for appid in [first, last] {
            assert_eq!(disable(&mut manifest, appid).unwrap(), [""; 0]);
        }
        assert!(!dir.at("game/dxgi.dll").exists());
    }
}

#[test]
fn a_switch_updates_a_folder_replaced_from_its_other_entry() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    shortcut(&dir, &mut manifest, false).unwrap();
    dir.write("game/dxgi.dll", ANOTHER);
    dir.write("src/dxgi.dll", "ReShade v2");
    shortcut(&dir, &mut manifest, true).unwrap();
    dir.write("src/dxgi.dll", "ReShade v3");
    assert_eq!(refresh(&mut manifest, |_| Ok(dir.sources())).left, [""; 0]);
    assert_eq!(dir.read("game/dxgi.dll"), "ReShade v3");
}

#[test]
fn a_switch_reaches_a_folder_whose_first_entry_only_uses_the_file() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    shortcut(&dir, &mut manifest, false).unwrap();
    let owner = manifest.entries.shift_remove(&70).unwrap();
    manifest.entries.insert(70, owner);
    dir.write("src/dxgi.dll", "ReShade v2");
    assert_eq!(refresh(&mut manifest, |_| Ok(dir.sources())).left, [""; 0]);
    assert_eq!(dir.read("game/dxgi.dll"), "ReShade v2");
}

#[test]
fn a_refused_replacement_forgets_nothing() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.write("src/dxgi.dll", ANOTHER);
    dir.write("game/dxgi.dll", ANOTHER);
    dir.enable(&mut manifest).unwrap();
    dir.write("src/dxgi.dll", "ReShade v2");
    dir.write(ANOTHER_BACKUP, "older");
    let e = replace(&dir, &mut manifest).unwrap_err();
    assert!(e.message().contains("Move or delete one of them"), "{e}");
    assert_eq!(disable(&mut manifest, 70).unwrap(), ["dxgi.dll"]);
}

#[test]
#[cfg(unix)]
fn a_link_set_aside_comes_back_also_when_its_file_is_gone() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.write("cfg/mod.dll", ANOTHER);
    let dll = dir.at("game/dxgi.dll");
    std::os::unix::fs::symlink("../cfg/mod.dll", &dll).unwrap();
    replace(&dir, &mut manifest).unwrap();
    dir.remove("cfg/mod.dll");
    disable(&mut manifest, 70).unwrap();
    assert!(dll.is_symlink() && !dir.at(ANOTHER_BACKUP).is_symlink());
}

#[test]
fn a_program_of_the_other_bitness_takes_no_file_of_the_first() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.write("src/d3dcompiler_47.dll", "vs_5_1, 64-bit");
    dir.enable(&mut manifest).unwrap();
    dir.write("src/dxgi.dll", ANOTHER); // the 32-bit build
    dir.write("src/d3dcompiler_47.dll", "vs_5_1, 32-bit");
    let before = dir.files("game");
    for replace in [false, true] {
        let e = dir
            .enable_as(&mut manifest, &dir.game(71, "game"), |s| {
                (s.bits, s.replace, s.engine_ini) = (32, replace, None);
            })
            .unwrap_err();
        assert!(e.message().contains("another bitness"), "{e}");
        let target = dir.text("game");
        let build = dir.at("src/dxgi.dll");
        assert!(check_dll(&manifest, 71, &target, "dxgi", 32, &build, replace).is_err());
        assert!(check_dll(&manifest, 71, &target, "dxgi", 64, &build, replace).is_ok());
    }
    assert_eq!(dir.files("game"), before);
    assert_eq!(dir.read("game/dxgi.dll"), "ReShade v1");
    // the game itself may change to it: its own file goes first, unless a shortcut keeps it in use
    let (target, build) = (dir.text("game"), dir.at("src/dxgi.dll"));
    assert!(check_dll(&manifest, 70, &target, "dxgi", 32, &build, false).is_ok());
    let mut shared = dir.manifest();
    let mut other = shared.entries[&70].clone();
    other.files.shift_remove("dxgi.dll");
    other.theirs = vec!["dxgi.dll".into()];
    shared.entries.insert(71, other);
    assert!(check_dll(&shared, 70, &target, "dxgi", 32, &build, false).is_err());
    // under another API: the compiler that is there stays
    dir.enable_as(&mut manifest, &dir.game(71, "game"), |s| {
        (s.bits, s.api, s.engine_ini) = (32, "d3d9", None);
        s.sources = vec![
            ("d3d9.dll".into(), dir.at("src/dxgi.dll")),
            (COMPILER.into(), dir.at("src/d3dcompiler_47.dll")),
        ];
    })
    .unwrap();
    assert_eq!(dir.read("game/d3dcompiler_47.dll"), "vs_5_1, 64-bit");
}

/// Cut at every step in a folder with two entries: the other one still on has its DLL, or theirs, which its page shows.
#[test]
#[cfg(unix)]
fn a_replacing_cut_in_one_entry_leaves_the_other_one_a_dll() {
    let ready = || {
        let dir = Dir::new();
        let mut manifest = dir.manifest();
        dir.enable(&mut manifest).unwrap();
        shortcut(&dir, &mut manifest, false).unwrap();
        dir.write("game/dxgi.dll", ANOTHER);
        dir
    };
    let dir = ready();
    let mut manifest = dir.manifest();
    fault::record();
    replace(&dir, &mut manifest).unwrap();
    let steps = fault::steps().len();
    fault::clear();
    for step in 0..steps {
        for kill in [true, false] {
            let at = format!("step {step}, kill {kill}");
            let dir = ready();
            let mut manifest = dir.manifest();
            match kill {
                true => fault::kill_at_step(step),
                false => fault::fail_at_step(step, fault::ENOSPC),
            }
            let _ = replace(&dir, &mut manifest);
            fault::clear();
            let mut next = dir.manifest();
            finish(&mut next);
            assert!(next.entries.contains_key(&71), "{at}");
            let dll = dir.read("game/dxgi.dll");
            assert_eq!(dll == "ReShade v1", dir.at(ANOTHER_BACKUP).exists(), "{at}");
            for appid in [70, 71] {
                disable(&mut next, appid).unwrap();
            }
            assert_eq!(dir.read("game/dxgi.dll"), ANOTHER, "{at}");
            assert!(!dir.at(ANOTHER_BACKUP).exists(), "{at}");
        }
    }
}

/// Killed or out of space at every step: the next start finds ours in place with theirs set aside, or theirs back.
#[test]
#[cfg(unix)]
fn a_replacing_cut_at_any_step_loses_no_file() {
    for was_on in [false, true] {
        let ready = || {
            let dir = Dir::new();
            if was_on {
                dir.enable(&mut dir.manifest()).unwrap();
            }
            dir.write("game/dxgi.dll", ANOTHER);
            dir
        };
        let dir = ready();
        let mut manifest = dir.manifest();
        fault::record();
        replace(&dir, &mut manifest).unwrap();
        let steps = fault::steps().len();
        fault::clear();
        assert!(steps > 5, "{steps}");
        for step in 0..steps {
            for kill in [true, false] {
                let at = format!("on {was_on}, step {step}, kill {kill}");
                let dir = ready();
                let mut manifest = dir.manifest();
                match kill {
                    true => fault::kill_at_step(step),
                    false => fault::fail_at_step(step, fault::ENOSPC),
                }
                let _ = replace(&dir, &mut manifest);
                fault::clear();
                let mut next = dir.manifest();
                assert_eq!(next.problem, "", "{at}");
                finish(&mut next);
                let dll = dir.read("game/dxgi.dll");
                match dir.at(ANOTHER_BACKUP).exists() {
                    true => {
                        assert_eq!(dll, "ReShade v1", "{at}");
                        assert_eq!(dir.read(ANOTHER_BACKUP), ANOTHER, "{at}");
                        assert!(next.entries.contains_key(&70), "{at}");
                    }
                    false => assert_eq!(dll, ANOTHER, "{at}"),
                }
                disable(&mut next, 70).unwrap();
                assert_eq!(dir.read("game/dxgi.dll"), ANOTHER, "{at}");
                assert!(!dir.at(ANOTHER_BACKUP).exists(), "{at}");
            }
        }
    }
}

#[test]
fn a_reshade_is_known_by_its_own_text() {
    let dir = Dir::new();
    let version = |data: &str| {
        dir.write("game/x.dll", data);
        reshade_version(&dir.at("game/x.dll"))
    };
    assert_eq!(version(ANOTHER).as_deref(), Some("5.9.2"));
    assert_eq!(
        version("crosire's ReShade version '%s'").as_deref(),
        Some("")
    );
    assert_eq!(version("an add-on for ReShade 6.9.0"), None);
    assert_eq!(reshade_version(&dir.at("game/none.dll")), None);
}

#[test]
fn other_reshades_in_a_folder_are_found() {
    let dir = Dir::new();
    let build = dir.at("src/dxgi.dll");
    let folder = dir.text("game");
    assert!(others(&folder, None, &[], &build).is_empty());
    dir.write("game/d3d9.dll", ANOTHER);
    dir.write("game/d3d11.dll", "a mod");
    let d3d9 = json!({"api": "d3d9", "reshade": true, "version": "5.9.2"});
    assert_eq!(others(&folder, None, &[], &build), [d3d9]);
    // the build in use is used as it is
    assert!(others(&folder, None, &[], &dir.at("game/d3d9.dll")).is_empty());
    // a game set up: its own DLL only, whatever took its place
    let mut entry = Entry::new("Game", &folder);
    entry.api = "d3d11".into();
    entry.files.insert("d3d11.dll".into(), "sum".into());
    let other = json!({"api": "d3d11", "reshade": false, "version": ""});
    assert_eq!(
        others(&folder, Some(&entry), &[entry.clone()], &build),
        [other]
    );
    entry.files["d3d11.dll"] = dk::fs::sha256(b"a mod");
    assert!(others(&folder, Some(&entry), &[entry.clone()], &build).is_empty());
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
    let mut kept = disable(&mut manifest, 70).unwrap();
    kept.sort();
    assert_eq!(kept, [ENGINE_INI, PRESET, "dxgi.dll"]);
    for name in changed {
        assert_eq!(std::fs::read(dir.at(name)).unwrap(), b"mine", "{name}");
    }
    assert!(manifest.entries.is_empty());
}

const COMPILER_BACKUP: &str = "d3dcompiler_47.dll.deckyreshade-backup";
const ENGINE_BACKUP: &str = "cfg/Engine.ini.deckyreshade-backup";

#[test]
fn a_game_set_up_for_another_program_or_api_is_turned_off_first() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    std::fs::create_dir(dir.at("game/bin")).unwrap();
    std::fs::write(dir.at("game/bin/game.exe"), "x").unwrap();
    let (files, entries) = (dir.files("game"), manifest.entries.clone());
    for (exe, api) in [("bin/game.exe", "dxgi"), ("game.exe", "d3d9")] {
        let e = dir
            .enable_as(&mut manifest, &dir.game(70, "game"), |s| {
                (s.exe, s.api) = (exe, api);
            })
            .unwrap_err();
        assert!(
            e.message().contains("turn it off first"),
            "{exe} {api}: {e}"
        );
        assert_eq!(dir.files("game"), files, "{exe} {api}");
        assert_eq!(manifest.entries, entries, "{exe} {api}");
    }
}

#[test]
fn the_games_own_compiler_is_used_when_it_can_and_set_aside_when_not() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    let compiler = "game/d3dcompiler_47.dll";
    let backup = format!("game/{COMPILER_BACKUP}");
    dir.write(compiler, "has vs_5_1 in it");
    dir.enable(&mut manifest).unwrap();
    assert!(!dir.at(&backup).exists());
    assert!(manifest.entries[&70].files.get(COMPILER).is_none());
    assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0]);
    assert_eq!(dir.read(compiler), "has vs_5_1 in it");

    let old = "the game's own, too old";
    dir.write(compiler, old);
    // a file of the backup's name that is not a copy of the game's: both stay as they are
    dir.write(&backup, "something else");
    let e = dir.enable(&mut manifest).unwrap_err();
    assert!(e.message().contains("leaving both alone"), "{e}");
    assert_eq!(dir.read(&backup), "something else");
    dir.remove(&backup);
    dir.assert_off("refused");
    // a copy is fine
    dir.write(&backup, old);
    dir.enable(&mut manifest).unwrap();
    assert_eq!(dir.read(&backup), old);
    assert_eq!(dir.read(compiler), "Microsoft's");
    disable(&mut manifest, 70).unwrap();
    dir.assert_off("off");
}

#[test]
#[cfg(unix)]
fn a_dangling_link_in_place_of_our_file_stops_the_turn_on() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    dir.remove("game/dxgi.dll");
    let dll = dir.at("game/dxgi.dll");
    std::os::unix::fs::symlink("/nowhere", &dll).unwrap();
    let e = dir.enable(&mut manifest).unwrap_err();
    assert!(e.message().contains("dxgi.dll already exists"), "{e}");
    assert_eq!(std::fs::read_link(&dll).unwrap(), Path::new("/nowhere"));
}

#[test]
fn a_turn_on_writes_the_settings_the_preset_and_readable_files() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    let technique = "AdvancedAutoHDR@AdvancedAutoHDR.fx";
    assert_eq!(
        dir.read("game/ReShadePreset.ini"),
        format!("Techniques={technique}\r\nTechniqueSorting={technique}\r\n")
    );
    let set_path = || read_ini(&dir.read("game/ReShade.ini"), "renodx", "Set_Path");
    assert_eq!(set_path(), None);
    let dll = dir.at("game/dxgi.dll");
    chmod(&dll, 0o600).unwrap();
    dir.enable_as(&mut manifest, &dir.game(70, "game"), |s| {
        s.settings = ini_values(json!({"renodx": {"Set_Path": "0"}}));
    })
    .unwrap();
    assert_eq!(set_path().as_deref(), Some("0"));
    assert_eq!(mode_of(&dll).unwrap(), 0o644);
}

#[test]
fn an_engine_ini_the_game_did_not_have_goes_again() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.remove("cfg/Engine.ini");
    for by_the_player in [false, true] {
        dir.enable(&mut manifest).unwrap();
        assert_eq!(dir.read("cfg/Engine.ini"), "[Sys]\nr.HDR=1\n");
        let meta = std::fs::metadata(dir.at("cfg/Engine.ini")).unwrap();
        // Windows has no mode to write it with
        assert!(cfg!(windows) || meta.permissions().readonly());
        if by_the_player {
            dir.remove("cfg/Engine.ini");
        }
        assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0]);
        assert_eq!(dir.files("cfg"), [""; 0], "{by_the_player}");
    }
    // the player's since
    dir.enable(&mut manifest).unwrap();
    dir.write("cfg/Engine.ini", "mine");
    assert_eq!(disable(&mut manifest, 70).unwrap(), [ENGINE_INI]);
    assert_eq!(dir.read("cfg/Engine.ini"), "mine");
}

#[test]
#[cfg(unix)]
fn an_engine_ini_comes_back_with_its_mode() {
    for mode in [0o444, 0o600] {
        let dir = Dir::new();
        let ini = dir.at("cfg/Engine.ini");
        chmod(&ini, mode).unwrap();
        let mut manifest = dir.manifest();
        dir.enable(&mut manifest).unwrap();
        assert!(dir.read("cfg/Engine.ini").contains("r.HDR=1"));
        assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0]);
        assert_eq!(dir.read("cfg/Engine.ini"), "[Core]\r\na=1\r\n");
        assert_eq!(mode_of(&ini).unwrap(), mode, "{mode:o}");
    }
}

/// The game writes its Engine.ini when it exits, with the values it started with: put back meanwhile, ours would stay
/// in it for good.
#[test]
#[cfg(unix)]
fn an_engine_ini_is_put_back_only_while_the_game_is_closed() {
    use crate::tests::Running;
    for wine in [false, true] {
        let dir = Dir::new();
        let prefix = dir.text("prefix");
        let settings =
            "prefix/pfx/drive_c/users/steamuser/AppData/Local/Proj/Saved/Config/WindowsNoEditor";
        std::fs::create_dir_all(dir.at(settings)).unwrap();
        std::fs::rename(dir.at("cfg/Engine.ini"), dir.at(settings).join(ENGINE_INI)).unwrap();
        dir.write("prefix/pfx/user.reg", NO_WINE_SETTING);
        let game = dir.game(70, "game");
        let with_ini = |s: &mut Setup| {
            let path = engine_ini_path(&prefix, "Proj");
            s.engine_ini.as_mut().unwrap().path = path;
        };
        let mut manifest = dir.manifest();
        let setup = Setup {
            prefix: if wine { &prefix } else { "" },
            ..dir.setup(&game, with_ini)
        };
        enable(&mut manifest, &setup).unwrap();
        let ini = format!("{settings}/{ENGINE_INI}");
        let now = || {
            let texts =
                [&ini, "prefix/pfx/user.reg", "settings/manifest.json"].map(|f| dir.read(f));
            (dir.files("game"), dir.files(settings), texts)
        };
        let on = now();
        assert!(on.2[0].contains("r.HDR=1"));

        let running = Running::new("sh", ("STEAM_COMPAT_DATA_PATH", &prefix));
        let e = disable(&mut manifest, 70).unwrap_err();
        assert_eq!(e.message(), CLOSE_FOR_INI);
        let without = dir.setup(&game, |s| {
            (s.engine_ini, s.choices) = (None, choices(false))
        });
        let e = set_up_again(&mut manifest, &without, &dir.at("src/dxgi.dll")).unwrap_err();
        assert_eq!(e.message(), CLOSE_FOR_INI);
        assert!(manifest.entries[&70].enabled_at.is_some());
        assert_eq!(now(), on, "refused before any change");

        // cut off earlier: a start while the game runs leaves the game in the list, for the next one
        let mut entry = manifest.entries[&70].clone();
        entry.enabled_at = None;
        manifest.record(70, &mut entry).unwrap();
        let cut = now();
        assert_eq!(finish(&mut dir.manifest()), [""; 0]);
        assert_eq!(now(), cut);
        drop(running);
        let mut next = dir.manifest();
        assert_eq!(finish(&mut next), ["Game"]);
        assert!(next.entries.is_empty());
        assert_eq!(dir.read(&ini), "[Core]\r\na=1\r\n");
        assert_eq!(dir.files(settings), [ENGINE_INI]);
        assert_eq!(dir.files("game"), [COMPILER, "game.exe"]);
        assert_eq!(dir.read("prefix/pfx/user.reg"), NO_WINE_SETTING);
    }
}

#[test]
fn an_engine_ini_that_cannot_be_changed_safely_stops_the_turn_on() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.write(ENGINE_BACKUP, "something else");
    let e = dir.enable(&mut manifest).unwrap_err();
    assert!(e.message().contains("leaving both alone"), "{e}");
    assert_eq!(dir.read(ENGINE_BACKUP), "something else");
    dir.remove(ENGINE_BACKUP);
    dir.assert_off("refused");
    // a copy left there is fine
    dir.write(ENGINE_BACKUP, "[Core]\r\na=1\r\n");
    dir.enable(&mut manifest).unwrap();
    disable(&mut manifest, 70).unwrap();
    dir.assert_off("off");
    // there, but not ours to read (root reads anything)
    #[cfg(unix)]
    if !dk::fs::is_root() {
        chmod(&dir.at("cfg/Engine.ini"), 0).unwrap();
        let e = dir.enable(&mut manifest).unwrap_err();
        let why = "could not change the game's Engine.ini";
        assert!(e.message().contains(why), "{e}");
        assert!(manifest.entries.is_empty());
        chmod(&dir.at("cfg/Engine.ini"), 0o644).unwrap();
        dir.assert_off("not readable");
    }
}

#[test]
fn an_engine_ini_without_its_copy_or_removed_by_the_player_loses_nothing() {
    let original = "[Core]\r\na=1\r\n";
    let ours = "[Core]\r\na=1\r\n\r\n[Sys]\r\nr.HDR=1\r\n";
    // (the copy is gone, what the player made of the file: "" is removed, what is there in the end)
    for (no_copy, player, after) in [
        (false, ours, original),
        (true, ours, ours),
        (true, "mine", "mine"),
        (false, "", original),
    ] {
        let at = format!("{no_copy} {player:?}");
        let dir = Dir::new();
        let mut manifest = dir.manifest();
        dir.enable(&mut manifest).unwrap();
        assert_eq!(dir.read("cfg/Engine.ini"), ours, "{at}");
        if no_copy {
            dir.remove(ENGINE_BACKUP);
        }
        match player {
            "" => dir.remove("cfg/Engine.ini"),
            text => dir.write("cfg/Engine.ini", text),
        }
        assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0], "{at}");
        assert_eq!(dir.read("cfg/Engine.ini"), after, "{at}");
        assert_eq!(dir.files("cfg"), [ENGINE_INI], "{at}");
    }
}

#[test]
fn an_engine_ini_that_cannot_be_put_back_does_not_keep_the_rest_on() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    dir.remove("cfg/Engine.ini");
    std::fs::create_dir_all(dir.at("cfg/Engine.ini/x")).unwrap(); // a folder in its place
    assert_eq!(disable(&mut manifest, 70).unwrap(), [ENGINE_INI]);
    assert_eq!(dir.files("game"), [COMPILER, "game.exe"]);
    assert!(dir.manifest().entries.is_empty());
    assert_eq!(dir.read(ENGINE_BACKUP), "[Core]\r\na=1\r\n");

    // a record that does not say whether the game had one: nothing is guessed, both files stay and the user is told
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    let ours = dir.read("cfg/Engine.ini");
    let ini = &mut manifest.entries[&70].engine_ini;
    ini.as_mut().unwrap().existed = None;
    assert_eq!(disable(&mut manifest, 70).unwrap(), [ENGINE_INI]);
    assert_eq!(dir.read("cfg/Engine.ini"), ours);
    assert_eq!(dir.read(ENGINE_BACKUP), "[Core]\r\na=1\r\n");
    assert!(dir.manifest().entries.is_empty());
}

#[test]
fn a_compiler_the_game_put_back_itself_is_left_there() {
    for (found, kept) in [
        ("the game's own, too old", vec![]),
        ("from an update", vec![COMPILER, COMPILER_BACKUP]),
    ] {
        let dir = Dir::new();
        let mut manifest = dir.manifest();
        dir.enable(&mut manifest).unwrap();
        dir.write("game/d3dcompiler_47.dll", found);
        assert_eq!(disable(&mut manifest, 70).unwrap(), kept, "{found}");
        assert_eq!(dir.read("game/d3dcompiler_47.dll"), found);
        let backup = dir.at("game").join(COMPILER_BACKUP);
        assert_eq!(backup.exists(), !kept.is_empty(), "{found}");
    }
}

#[test]
fn a_game_in_another_folder_has_no_say_in_this_ones_files() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    std::fs::create_dir(dir.at("game2")).unwrap();
    std::fs::write(dir.at("game2/game.exe"), "x").unwrap();
    dir.write("game/dxgi.dll", "ReShade v1"); // the user's, the same as ours
    dir.enable(&mut manifest).unwrap();
    dir.enable_as(&mut manifest, &dir.game(71, "game2"), |s| {
        s.engine_ini = None
    })
    .unwrap();
    let (files, entry) = (dir.files("game2"), manifest.entries[&71].clone());
    assert!(entry.files.contains_key("dxgi.dll"));
    assert_eq!(disable(&mut manifest, 70).unwrap(), ["dxgi.dll"]);
    dir.remove("game/dxgi.dll");
    dir.assert_off("70 off");
    assert_eq!(dir.files("game2"), files);
    assert_eq!(manifest.entries[&71], entry);
}

#[test]
fn only_the_files_the_other_entry_uses_become_its_own() {
    for hdr in [true, false] {
        let dir = Dir::new();
        let mut manifest = dir.manifest();
        dir.enable(&mut manifest).unwrap();
        // the same folder, without the add-on
        dir.enable_as(&mut manifest, &dir.game(71, "game"), |s| {
            s.sources.retain(|(n, _)| n != "AutoHDR.addon64");
            (s.choices.autohdr, s.preset, s.engine_ini) = (hdr, None, None);
        })
        .unwrap();
        assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0]);
        let mut left = vec![COMPILER, COMPILER_BACKUP, "dxgi.dll", "game.exe"];
        let mut own = vec![COMPILER, "dxgi.dll"];
        if hdr {
            left.insert(0, PRESET);
            own.insert(0, PRESET);
        }
        assert_eq!(dir.files("game"), left, "hdr {hdr}");
        let files = &manifest.entries[&71].files;
        let mut names: Vec<&str> = files.keys().map(String::as_str).collect();
        names.sort();
        assert_eq!(names, own, "hdr {hdr}");
        assert_eq!(disable(&mut manifest, 71).unwrap(), [""; 0]);
        dir.assert_off(&format!("hdr {hdr}"));
    }
}

#[test]
fn a_wine_setting_that_cannot_be_made_names_the_page_of_the_other_way() {
    let dir = Scratch::new("registry-refused");
    let own = format!(
        "WINE\n\n{} 1\n\"opengl32\"=\"builtin\"\n",
        section("game.exe")
    );
    dir.file("pfx/user.reg", &own);
    for exe in ["game.exe", "bad\"name.exe"] {
        let refused = set_dll_override(&s(&dir.0), exe, "opengl32", || Ok(())).unwrap_err();
        let why = refused.message();
        assert!(
            why.ends_with("urn on \"Use launch options\" (ReShade version page) instead"),
            "{why}"
        );
    }
}

#[test]
fn a_wine_setting_at_the_edge_of_the_file_is_taken_back_alone() {
    let dir = Scratch::new("registry-edges");
    let prefix = s(&dir.0);
    let ours = format!("{} 1\n\"opengl32\"=\"native,builtin\"", section("game.exe"));
    for (text, after) in [
        // last in the file, without a line end
        (format!("WINE\n\n{ours}"), "WINE"),
        // right below another line, which stays
        (
            format!("WINE\nx=1\n{ours}\n[Next] 1\ny=2\n"),
            "WINE\nx=1\n[Next] 1\ny=2\n",
        ),
        // first in the file
        (format!("{ours}\n\n[Next] 1\n"), "\n[Next] 1\n"),
    ] {
        let reg = dir.file("pfx/user.reg", &text);
        assert!(!set_dll_override(&prefix, "game.exe", "opengl32", || Ok(())).unwrap());
        remove_dll_override(&prefix, "game.exe", "opengl32").unwrap();
        assert_eq!(std::fs::read_to_string(reg).unwrap(), after, "{text}");
    }
    // the prefix was deleted, or cannot be read
    let reg = dir.0.join("pfx/user.reg");
    std::fs::remove_file(&reg).unwrap();
    remove_dll_override(&prefix, "game.exe", "opengl32").unwrap();
    std::fs::create_dir(&reg).unwrap();
    assert!(remove_dll_override(&prefix, "game.exe", "opengl32").is_err());
}

#[test]
#[cfg(unix)]
fn only_a_process_that_runs_in_the_prefix_keeps_it_busy() {
    use crate::tests::Running;
    let dir = Scratch::new("busy-prefix");
    std::fs::create_dir(dir.0.join("pfx")).unwrap();
    let (prefix, pfx) = (s(&dir.0), s(&dir.0.join("pfx")));
    let other = s(&dir.0.join("other"));
    for (name, value, busy) in [
        ("STEAM_COMPAT_DATA_PATH", &prefix, true),
        ("WINEPREFIX", &pfx, true),
        ("WINEPREFIX", &other, false),
        ("SOME_OTHER_PATH", &prefix, false),
        ("SOME_OTHER_PATH", &pfx, false),
    ] {
        let running = Running::new("sh", (name, value));
        assert_eq!(prefix_in_use(&prefix), busy, "{name}={value}");
        drop(running);
        assert!(!prefix_in_use(&prefix), "{name}={value}, closed");
    }
}

#[test]
fn text_paths_join_and_split() {
    for (a, b, want) in [
        ("/a", "b", "/a/b"),
        ("/a/", "b", "/a/b"),
        ("/a", "/b", "/b"),
        ("", "b", "b"),
        ("/a", "", "/a/"),
    ] {
        assert_eq!(join(a, b), want, "{a:?} {b:?}");
    }
    for (path, want) in [
        ("/a/b", "/a"),
        ("/a//b", "/a"),
        ("/a", "/"),
        ("a", ""),
        ("", ""),
    ] {
        assert_eq!(dirname(path), want, "{path:?}");
    }
}

#[test]
fn a_log_counts_from_two_seconds_before_the_start() {
    let dir = Scratch::new("mtime");
    let folder = s(&dir.0);
    let loaded = |since| loaded_since(&folder, since);
    assert!(!loaded(0.0), "no log");
    let written = 1_700_000_000.25;
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(written);
    let log = std::fs::File::create(dir.0.join(LOG)).unwrap();
    log.set_modified(time).unwrap();
    drop(log);
    assert_eq!(mtime(&dir.0.join(LOG)), Some(written));
    for (since, want) in [(-100.0, true), (0.0, true), (2.0, true), (2.25, false)] {
        assert_eq!(loaded(written + since), want, "{since}");
    }
}

#[test]
fn a_utf_16_text_cut_inside_a_character_shows_it() {
    for (data, want) in [
        (&b"\xff\xfea\0b"[..], "a\u{fffd}"),
        (b"\xfe\xff\0a\0", "a\u{fffd}"),
        (b"\xff\xfea\0b\0", "ab"),
    ] {
        assert_eq!(Encoding::Utf16.decode(data), want, "{data:?}");
    }
}

#[test]
fn search_paths_above_every_section_join_ours_at_once() {
    for end in ["\n", "\r\n"] {
        let text = ["EffectSearchPaths=C:\\mine", "x=1", "[OVERLAY]", "y=2"].join(end);
        let once = with_shader_paths(&text, "/s");
        assert_eq!(
            once,
            "[GENERAL]\nTextureSearchPaths=Z:\\s\\Textures\\**\n\n\
             EffectSearchPaths=C:\\mine,Z:\\s\\Shaders\\**\nx=1\n[OVERLAY]\ny=2\n"
        );
        assert_eq!(with_shader_paths(&once, "/s"), once, "added once");
    }
    let out = with_shader_paths("TextureSearchPaths=\n", "/s");
    assert_eq!(out.matches("TextureSearchPaths=").count(), 1, "{out}");
}

#[test]
fn only_line_ends_end_a_line_of_an_ini() {
    for c in "\x0b\x0c\x1c\x1d\x1e\u{85}\u{2028}\u{2029}".chars() {
        let text = format!("[GENERAL]\nPresetPath=.\\a{c}b.ini\nEffectSearchPaths=C:\\a{c}b{c}\n");
        let out = with_shader_paths(&text, "/s");
        assert!(
            out.contains(&format!("\nPresetPath=.\\a{c}b.ini\n")),
            "{out:?}"
        );
        let paths = format!("\nEffectSearchPaths=C:\\a{c}b{c},Z:\\s\\Shaders\\**\n");
        assert!(out.contains(&paths), "{out:?}");
        assert_eq!(with_hdr(&text), format!("{text}\n[HDR]\nEnableHDR=1\n"));
    }
    assert_eq!(
        with_hdr("[HDR]\rEnableHDR=0\rx=1"),
        "[HDR]\nEnableHDR=1\nx=1\n"
    );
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
fn a_comma_in_a_shader_folder_stays_escaped() {
    let ours = r"Z:\s\Shaders\**";
    for (users, kept) in [
        (r"C:\a,,b", r"C:\a,,b,"),
        (r"C:\a,,b,D:\c", r"C:\a,,b,D:\c,"),
        (r"C:\a,,,D:\c", r"C:\a,,,D:\c,"), // "C:\a," and "D:\c"
        (r"C:\a,,", r"C:\a,,,"),
        // an empty element would join the next comma into an escaped one
        (r"C:\a,", r"C:\a,"),
        (r",C:\a", r"C:\a,"),
        ("", ""),
    ] {
        let once = with_shader_paths(&format!("[GENERAL]\nEffectSearchPaths={users}\n"), "/s");
        let want = format!("\nEffectSearchPaths={kept}{ours}\n");
        assert!(once.contains(&want), "{users}: {once}");
        assert_eq!(with_shader_paths(&once, "/s"), once, "added once");
    }
    // the folder of ours has one
    let fresh = ini_text("/a,b");
    assert!(
        fresh.contains("\nEffectSearchPaths=Z:\\a,,b\\Shaders\\**\n"),
        "{fresh}"
    );
    assert_eq!(with_shader_paths(&fresh, "/a,b"), fresh);
}

#[test]
fn an_engine_ini_in_utf_16_is_read_and_written_as_such() {
    let dir = Dir::new();
    let ini = dir.at("cfg/Engine.ini");
    let original = Encoding::Utf16.encode("[Core]\r\nName=Zażółć\r\n");
    std::fs::write(&ini, &original).unwrap();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    assert_eq!(
        Encoding::Utf16.decode(&std::fs::read(&ini).unwrap()),
        "[Core]\r\nName=Zażółć\r\n\r\n[Sys]\r\nr.HDR=1\r\n"
    );
    disable(&mut manifest, 70).unwrap();
    assert_eq!(std::fs::read(&ini).unwrap(), original);
}

#[test]
fn an_unreal_game_and_its_settings_are_found() {
    let dir = Dir::new();
    let make = |name: &str| std::fs::create_dir_all(dir.at(name)).unwrap();
    let root = dir.text("ue");
    assert_eq!(unreal_project(&root, "Proj/Binaries/Win64/P.exe"), "Proj");
    assert_eq!(unreal_project(&root, r"a\Proj\Binaries\P.exe"), "Proj");
    // first in the path: no folder holds it
    assert_eq!(unreal_project(&root, "Binaries/Win64/P.exe"), "");
    assert_eq!(unreal_project(&root, "Binaries/Binaries/P.exe"), "P.exe");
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
        sources: vec![("opengl32.dll".into(), dll.clone())],
        shaders_dir: "/shaders",
        prefix: &prefix,
        preset: None,
        settings: IniValues::new(),
        engine_ini: None,
        replace: false,
        choices: choices(false),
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
    assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0]);
    assert!(!to.join("common/Game/bin/opengl32.dll").exists());
    let reg = std::fs::read(to.join("compatdata/70/pfx/user.reg")).unwrap();
    assert_eq!(reg, b"WINE\n");
}

/// Where the record of an Engine.ini points after the game moved, by what became of its prefix.
#[test]
#[cfg(unix)]
fn the_path_of_an_engine_ini_follows_a_prefix_that_moved() {
    let ini = "pfx/drive_c/Engine.ini";
    for (what, follows) in [
        ("moved", true),
        ("copied", false),  // the old file is still there
        ("deleted", false), // nothing to point to
        ("moved, the file elsewhere", false),
    ] {
        let (steam, card, mut manifest) = on_a_card();
        let (from, to) = (card.join("steamapps"), steam.root.join("steamapps"));
        let (old, new) = (from.join("compatdata/70"), to.join("compatdata/70"));
        steam.file(&old.join(ini), b"x");
        let recorded = match what {
            "moved, the file elsewhere" => s(&steam.home.join("gone").join(ini)),
            _ => s(&old.join(ini)),
        };
        manifest.entries[&70].engine_ini = Some(IniRecord {
            path: recorded.clone(),
            existed: Some(true),
            mode: None,
            sha256: String::new(),
        });
        for part in ["common/Game", "appmanifest_70.acf"] {
            std::fs::rename(from.join(part), to.join(part)).unwrap();
        }
        match what {
            "copied" => steam.file(&new.join("pfx/user.reg"), b"WINE\n"),
            "deleted" => std::fs::remove_dir_all(&old).unwrap(),
            _ => {
                std::fs::create_dir_all(to.join("compatdata")).unwrap();
                std::fs::rename(&old, &new).unwrap();
            }
        }
        let games = crate::games::scan(&steam.root);
        let changed = follow_moved(&mut manifest, &games, &steam.root).unwrap();
        assert_eq!(changed.len(), 1, "{what}");
        let want = if follows { s(&new.join(ini)) } else { recorded };
        let saved = Manifest::open(steam.home.join("manifest.json"));
        let ini = saved.entries[&70].engine_ini.as_ref().unwrap();
        assert_eq!(ini.path, want, "{what}");
    }
}

#[test]
#[cfg(unix)]
fn turning_off_forgets_a_deleted_game_and_refuses_one_whose_card_is_out() {
    let (steam, card, mut manifest) = on_a_card();
    let out = steam.home.join("card-out");
    std::fs::rename(&card, &out).unwrap();
    let e = disable(&mut manifest, 70).unwrap_err();
    assert!(e.message().contains("is its SD card in?"), "{e}");
    let saved = || Manifest::open(steam.home.join("manifest.json")).entries;
    assert_eq!((manifest.entries.len(), saved().len()), (1, 1));
    std::fs::rename(&out, &card).unwrap();
    std::fs::remove_dir_all(card.join("steamapps/common/Game")).unwrap();
    assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0]);
    assert_eq!((manifest.entries.len(), saved().len()), (0, 0));
}

#[test]
#[cfg(unix)]
fn a_game_is_forgotten_when_uninstalled_not_when_its_card_is_out() {
    let (steam, card, mut manifest) = on_a_card();
    let out = steam.home.join("card-out");
    std::fs::rename(&card, &out).unwrap();
    let changed = follow_moved(&mut manifest, &[], &steam.root).unwrap();
    assert_eq!(changed, [""; 0]);
    assert!(manifest.entries.contains_key(&70));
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

/// A game reached through a link to a card, or right under the mount point of a drive, which stays as an empty folder.
#[test]
#[cfg(unix)]
fn a_game_behind_a_link_or_on_an_unmounted_drive_is_not_a_deleted_one() {
    for linked in [true, false] {
        let dir = Dir::new();
        std::fs::create_dir(dir.at("mount")).unwrap();
        dir.write("game/dxgi.dll", ANOTHER);
        std::fs::rename(dir.at("game"), dir.at("card")).unwrap();
        let (folder, there) = match linked {
            true => {
                std::os::unix::fs::symlink(dir.at("card"), dir.at("game")).unwrap();
                ("game", "card")
            }
            false => {
                std::fs::rename(dir.at("card"), dir.at("mount/Game")).unwrap();
                ("mount/Game", "mount/Game")
            }
        };
        let mut manifest = dir.manifest();
        dir.enable_as(&mut manifest, &dir.game(70, folder), |s| s.replace = true)
            .unwrap();
        std::fs::rename(dir.at(there), dir.at("out")).unwrap();
        let changed = follow_moved(&mut manifest, &[], &dir.0).unwrap();
        assert_eq!(changed, [""; 0], "linked {linked}");
        let e = disable(&mut manifest, 70).unwrap_err();
        assert!(e.message().contains("is its SD card in?"), "{e}");
        std::fs::rename(dir.at("out"), dir.at(there)).unwrap();
        assert_eq!(disable(&mut dir.manifest(), 70).unwrap(), [""; 0]);
        assert_eq!(dir.read(&format!("{there}/dxgi.dll")), ANOTHER);
        assert_eq!(dir.files(there), [COMPILER, "dxgi.dll", "game.exe"]);
    }
}

/// The only game of its folder: in the home folder, or on a drive that is mounted, nothing there means it was deleted.
#[test]
#[cfg(unix)]
fn a_deleted_game_that_was_alone_in_its_folder_is_forgotten() {
    use crate::tests::HOME;
    struct Drive(PathBuf);
    impl Drop for Drive {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let dir = Dir::new();
    // a mount every Linux has and everybody can write to
    let drive = Drive(format!("/dev/shm/reshade-{}", std::process::id()).into());
    for (games, home) in [(dir.at("home/Games"), true), (drive.0.join("Games"), false)] {
        for scanned in [true, false] {
            let folder = games.join("Mine");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("game.exe"), "x").unwrap();
            let mut manifest = dir.manifest();
            let game = Game {
                install_dir: s(&folder),
                ..dir.game(70, "")
            };
            dir.enable_as(&mut manifest, &game, |_| {}).unwrap();
            std::fs::remove_dir_all(&folder).unwrap();
            HOME.set(home.then(|| dir.at("home")));
            let left = match scanned {
                true => follow_moved(&mut manifest, &[], &dir.0),
                false => disable(&mut manifest, 70),
            };
            HOME.set(None);
            let want = scanned.then_some("Game is no longer installed");
            assert_eq!(left.unwrap(), Vec::from_iter(want), "home {home}");
            assert!(dir.manifest().entries.is_empty(), "home {home}");
            let _ = std::fs::remove_file(dir.at(ENGINE_BACKUP));
            dir.write("cfg/Engine.ini", "[Core]\r\na=1\r\n");
        }
    }
    // a link in the home folder to where a drive is mounted is no folder of the home
    std::fs::create_dir(dir.at("mount")).unwrap();
    std::os::unix::fs::symlink(dir.at("mount"), dir.at("home/drive")).unwrap();
    HOME.set(Some(dir.at("home")));
    let linked = may_be_mount_point(&dir.at("home/drive"));
    HOME.set(None);
    assert!(linked);
}

/// The folder itself counts wherever it is; above it, a mount right below / (/home, /var, here /proc) is the system's.
#[test]
#[cfg(target_os = "linux")]
fn a_mount_of_the_systems_own_is_no_mounted_drive() {
    assert!(!may_be_mount_point(Path::new("/proc")));
    assert!(may_be_mount_point(Path::new("/proc/self")));
}

/// Ours brought by a switch to the bytes of the ReShade that was set aside.
#[cfg(unix)]
fn ours_became_the_users_build() -> (Dir, Manifest) {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.write("game/dxgi.dll", ANOTHER);
    replace(&dir, &mut manifest).unwrap();
    dir.write("src/dxgi.dll", ANOTHER);
    assert_eq!(refresh(&mut manifest, |_| Ok(dir.sources())).updated, 1);
    (dir, manifest)
}

/// What a turn-off that failed in part gave back is the user's, also with the bytes of ours.
#[test]
#[cfg(unix)]
fn a_file_given_back_is_not_taken_out_by_the_next_try() {
    if dk::fs::is_root() {
        return; // root writes there
    }
    for start in [false, true] {
        for users in [true, false] {
            let at = format!("start {start}, users {users}");
            let (dir, mut manifest) = match users {
                true => ours_became_the_users_build(),
                false => {
                    let dir = Dir::new();
                    let mut manifest = dir.manifest();
                    dir.enable(&mut manifest).unwrap();
                    (dir, manifest)
                }
            };
            chmod(&dir.at("cfg"), 0o555).unwrap();
            disable(&mut manifest, 70).unwrap_err();
            chmod(&dir.at("cfg"), 0o755).unwrap();
            if !users {
                dir.write("game/dxgi.dll", "ReShade v1"); // the same build, put there after that
            }
            let dll = dir.read("game/dxgi.dll");
            let mut manifest = dir.manifest();
            match start {
                true => assert_eq!(finish(&mut manifest), ["Game"], "{at}"),
                false => assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0], "{at}"),
            }
            assert_eq!(dir.read("game/dxgi.dll"), dll, "{at}");
            dir.remove("game/dxgi.dll");
            dir.assert_off(&at);
        }
    }
}

/// Turning on makes no folder: not for Engine.ini where the prefix went, nor behind a link to a drive that is out.
#[test]
#[cfg(unix)]
fn an_engine_ini_whose_folder_went_is_not_made_anew() {
    for linked in [true, false] {
        let dir = Dir::new();
        let mut manifest = dir.manifest();
        std::fs::rename(dir.at("cfg"), dir.at("out")).unwrap();
        if linked {
            std::fs::create_dir_all(dir.at("cfg")).unwrap();
            std::fs::create_dir(dir.at("mount")).unwrap();
            let ini = dir.at("mount/sync/Engine.ini");
            std::os::unix::fs::symlink(ini, dir.at("cfg/Engine.ini")).unwrap();
        }
        let e = dir.enable(&mut manifest).unwrap_err();
        assert!(
            e.message().contains("settings folder is not available"),
            "{e}"
        );
        assert!(manifest.entries.is_empty());
        assert_eq!(dir.files("game"), [COMPILER, "game.exe"]);
        match linked {
            true => assert_eq!(dir.files("mount"), [""; 0]),
            false => assert!(!dir.at("cfg").exists()),
        }
    }
}

/// A game half off can be turned on again, alone or with another entry for its folder, and off after that.
#[test]
#[cfg(unix)]
fn a_game_left_half_off_can_be_turned_on_again() {
    if dk::fs::is_root() {
        return; // root writes there
    }
    for locked in ["cfg", "game"] {
        for shared in [false, true] {
            for (first, last) in [(70, 71), (71, 70)] {
                let at = format!("{locked}, shared {shared}, {first} off first");
                let dir = Dir::new();
                let mut manifest = dir.manifest();
                dir.write("game/dxgi.dll", ANOTHER);
                replace(&dir, &mut manifest).unwrap();
                if shared {
                    shortcut(&dir, &mut manifest, false).unwrap();
                }
                chmod(&dir.at(locked), 0o555).unwrap();
                let _ = disable(&mut manifest, 70); // with another entry nothing in the game's folder has to go
                chmod(&dir.at(locked), 0o755).unwrap();
                let mut manifest = dir.manifest();
                replace(&dir, &mut manifest).unwrap();
                assert_eq!(dir.read("game/dxgi.dll"), "ReShade v1", "{at}");
                assert_eq!(dir.read(ANOTHER_BACKUP), ANOTHER, "{at}");
                assert_eq!(disable(&mut manifest, first).unwrap(), [""; 0], "{at}");
                assert_eq!(disable(&mut manifest, last).unwrap(), [""; 0], "{at}");
                assert_eq!(dir.read("game/dxgi.dll"), ANOTHER, "{at}");
                dir.remove("game/dxgi.dll");
                dir.assert_off(&at);
            }
        }
    }
}

/// The same when the turn-off is cut before any of its saves, and the next start goes on.
#[test]
#[cfg(unix)]
fn a_file_given_back_is_not_taken_out_after_a_cut() {
    use crate::tests::SAVES;
    for save in 0.. {
        let (dir, mut manifest) = ours_became_the_users_build();
        SAVES.set(Some(save));
        let off = std::panic::AssertUnwindSafe(|| disable(&mut manifest, 70));
        let cut = std::panic::catch_unwind(off).is_err();
        SAVES.set(None);
        finish(&mut dir.manifest());
        let _ = disable(&mut dir.manifest(), 70);
        assert_eq!(dir.read("game/dxgi.dll"), ANOTHER, "save {save}");
        dir.remove("game/dxgi.dll");
        dir.assert_off(&format!("save {save}"));
        if !cut {
            assert_eq!(save, 3); // half off, ours out, out of the list
            break;
        }
    }
}

/// A disk that fails to keep what was done: the game stays in the list with all of it, and the next try goes on.
#[test]
fn a_disk_that_fails_to_sync_keeps_the_game_in_the_list() {
    use crate::tests::SYNCS;
    for n in 0..3 {
        let dir = Dir::new();
        let mut manifest = dir.manifest();
        dir.write("game/dxgi.dll", ANOTHER);
        replace(&dir, &mut manifest).unwrap();
        SYNCS.set(Some(n));
        let e = disable(&mut manifest, 70).unwrap_err();
        SYNCS.set(None);
        assert!(e.message().contains("not fully turned off"), "{n}: {e}");
        let entry = &dir.manifest().entries[&70];
        assert_eq!(entry.files.is_empty(), n > 0, "{n}");
        assert_eq!(entry.backups.is_empty(), n == 1, "{n}"); // 1 is the folder of Engine.ini
        assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0], "{n}");
        assert_eq!(dir.read("game/dxgi.dll"), ANOTHER, "{n}");
        dir.remove("game/dxgi.dll");
        dir.assert_off(&format!("{n}"));
    }
}

/// The game is in another library and the card it was on is out. Moved there, it takes over the records of its shortcut;
/// installed a second time, the shortcut to the copy on the card stays.
#[test]
fn a_shortcut_stays_with_the_copy_that_has_its_files() {
    for moved in [true, false] {
        shortcut_on_a_card(moved);
    }
}

fn shortcut_on_a_card(moved: bool) {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.write("game/dxgi.dll", ANOTHER);
    std::fs::create_dir_all(dir.at("card/common")).unwrap();
    std::fs::rename(dir.at("game"), dir.at("card/common/Game")).unwrap();
    let old = "card/common/Game";
    for appid in [71, 70] {
        dir.enable_as(&mut manifest, &dir.game(appid, old), |s| {
            (s.engine_ini, s.replace) = (None, true);
        })
        .unwrap();
    }
    std::fs::create_dir_all(dir.at("int/common")).unwrap();
    if moved {
        std::fs::rename(dir.at(old), dir.at("int/common/Game")).unwrap();
    } else {
        std::fs::create_dir(dir.at("int/common/Game")).unwrap();
        std::fs::write(dir.at("int/common/Game/game.exe"), "x").unwrap();
    }
    std::fs::rename(dir.at("card"), dir.at("out")).unwrap();
    let games = [dir.game(70, "int/common/Game")];
    let changed = follow_moved(&mut manifest, &games, &dir.0).unwrap();
    assert!(
        changed.last().unwrap().starts_with("Game moved to"),
        "{changed:?}"
    );
    assert_eq!(manifest.entries.contains_key(&71), !moved, "{changed:?}");
    std::fs::rename(dir.at("out"), dir.at("card")).unwrap();
    assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0]);
    assert_eq!(disable(&mut manifest, 71).unwrap(), [""; 0]);
    let first = if moved { "int/common/Game" } else { old };
    assert_eq!(dir.read(&format!("{first}/dxgi.dll")), ANOTHER);
    assert_eq!(dir.files(first), [COMPILER, "dxgi.dll", "game.exe"]);
}

/// Engine.ini, or the whole prefix, behind a link to a drive that is out: nothing is made in its place, and the game
/// stays in the list until it is back. Another entry for the folder is turned off as usual meanwhile.
#[test]
#[cfg(unix)]
fn an_engine_ini_or_prefix_on_a_drive_that_is_out_waits_for_it() {
    for (link, shared) in [("Engine.ini", false), ("Engine.ini", true), ("", false)] {
        let at = format!("{link:?}, shared {shared}");
        let dir = Dir::new();
        std::fs::create_dir(dir.at("drive")).unwrap();
        std::fs::rename(dir.at("cfg"), dir.at("drive/cfg")).unwrap();
        match link {
            "" => std::os::unix::fs::symlink(dir.at("drive/cfg"), dir.at("cfg")).unwrap(),
            _ => {
                std::fs::create_dir(dir.at("cfg")).unwrap();
                let ini = dir.at("drive/cfg/Engine.ini");
                std::os::unix::fs::symlink(ini, dir.at("cfg/Engine.ini")).unwrap();
            }
        }
        dir.write("game/dxgi.dll", ANOTHER);
        let mut manifest = dir.manifest();
        replace(&dir, &mut manifest).unwrap();
        if shared {
            shortcut(&dir, &mut manifest, false).unwrap();
        }
        std::fs::rename(dir.at("drive"), dir.at("out")).unwrap();
        std::fs::create_dir(dir.at("drive")).unwrap(); // its mount point
        let e = disable(&mut manifest, 70).unwrap_err();
        assert!(e.message().contains("is its drive in?"), "{at}: {e}");
        assert_eq!(dir.files("drive"), [""; 0], "{at}");
        if shared {
            assert_eq!(disable(&mut manifest, 71).unwrap(), [""; 0], "{at}");
        }
        assert_eq!(dir.read("game/dxgi.dll"), ANOTHER, "{at}");
        std::fs::remove_dir(dir.at("drive")).unwrap();
        std::fs::rename(dir.at("out"), dir.at("drive")).unwrap();
        assert_eq!(finish(&mut dir.manifest()), ["Game"], "{at}");
        assert_eq!(dir.read("cfg/Engine.ini"), "[Core]\r\na=1\r\n", "{at}");
        dir.remove("game/dxgi.dll");
        dir.assert_off(&at);
    }
}

#[test]
#[cfg(unix)]
fn a_wine_setting_on_a_card_that_is_out_waits_for_it() {
    let (steam, card, mut manifest) = on_a_card();
    let (prefix, out) = (card.join("steamapps/compatdata/70"), steam.home.join("out"));
    std::fs::rename(&prefix, &out).unwrap();
    std::os::unix::fs::symlink(steam.home.join("nowhere"), &prefix).unwrap();
    let e = disable(&mut manifest, 70).unwrap_err();
    assert!(e.message().contains("prefix is not available"), "{e}");
    assert!(manifest.entries[&70].enabled_at.is_some());
    std::fs::remove_file(&prefix).unwrap();
    std::fs::rename(&out, &prefix).unwrap();
    assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0]);
    let reg = std::fs::read(prefix.join("pfx/user.reg")).unwrap();
    assert!(!String::from_utf8_lossy(&reg).contains("opengl32"));
}

/// Two switches in a row that a full disk stops at the same step, any of them: our DLL is still known as ours.
#[test]
#[cfg(unix)]
fn a_dll_two_failed_switches_ago_is_still_ours() {
    let build = |dir: &Dir, version: &str| {
        dir.write("src/dxgi.dll", version);
        dir.write("src/AutoHDR.addon64", version);
    };
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    build(&dir, "ReShade v2");
    fault::record();
    refresh(&mut manifest, |_| Ok(dir.sources()));
    let steps = fault::steps().len();
    fault::clear();
    for step in 0..steps {
        let at = format!("step {step}");
        let dir = Dir::new();
        let mut manifest = dir.manifest();
        dir.enable(&mut manifest).unwrap();
        for version in ["ReShade v2", "ReShade v3"] {
            build(&dir, version);
            fault::fail_at_step(step, fault::ENOSPC);
            refresh(&mut manifest, |_| Ok(dir.sources()));
            fault::clear();
        }
        let mut manifest = dir.manifest();
        let done = refresh(&mut manifest, |_| Ok(dir.sources()));
        assert_eq!((done.failed.len(), done.left.len()), (0, 0), "{at}");
        assert_eq!(dir.read("game/dxgi.dll"), "ReShade v3", "{at}");
        assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0], "{at}");
        dir.assert_off(&at);
    }
}

/// The same when the second build comes with turning the game on again.
#[test]
#[cfg(unix)]
fn a_dll_a_failed_switch_left_is_ours_when_turning_on_again_fails_too() {
    let ready = || {
        let dir = Dir::new();
        let mut manifest = dir.manifest();
        dir.enable(&mut manifest).unwrap();
        // the switch was recorded and never written
        let entry = &mut manifest.entries[&70];
        let old = entry.files["dxgi.dll"].clone();
        entry.files["dxgi.dll"] = dk::fs::sha256(b"ReShade v2");
        entry.replacing.insert("dxgi.dll".into(), old);
        manifest.save().unwrap();
        dir.write("src/dxgi.dll", "ReShade v3");
        (dir, manifest)
    };
    let (dir, mut manifest) = ready();
    fault::record();
    dir.enable(&mut manifest).unwrap();
    let steps = fault::steps().len();
    fault::clear();
    for step in 0..steps {
        let (dir, mut manifest) = ready();
        fault::fail_at_step(step, fault::ENOSPC);
        let _ = dir.enable(&mut manifest);
        fault::clear();
        let kept = disable(&mut dir.manifest(), 70).unwrap();
        assert_eq!(kept, [""; 0], "step {step}");
        dir.assert_off(&format!("step {step}"));
    }
}

/// A folder the system lets nobody write: the game stays in the list until its files are out.
#[test]
#[cfg(unix)]
fn files_the_system_does_not_let_go_stay_on_record_until_they_are_out() {
    if dk::fs::is_root() {
        return; // root writes there
    }
    for (locked, what) in [
        ("game", "dxgi.dll: Permission denied"),
        ("cfg", "Engine.ini: Permission denied"),
    ] {
        for shared in [false, true] {
            let at = format!("{locked}, shared {shared}");
            let dir = Dir::new();
            let mut manifest = dir.manifest();
            dir.write("game/dxgi.dll", ANOTHER);
            replace(&dir, &mut manifest).unwrap();
            if shared {
                dir.enable_as(&mut manifest, &dir.game(71, "game"), |s| {
                    s.sources.remove(0);
                    (s.api, s.engine_ini) = ("d3d9", None);
                })
                .unwrap();
            }
            chmod(&dir.at(locked), 0o555).unwrap();
            for _ in 0..2 {
                let e = disable(&mut manifest, 70).unwrap_err();
                assert!(e.is_refusal() && e.message().contains(what), "{at}: {e}");
                assert!(!e.message().contains("No such file"), "{at}: {e}");
            }
            // another API: refused as well, with nothing forgotten
            change_api(&dir, &mut manifest, 70, "d3d11").unwrap_err();
            chmod(&dir.at(locked), 0o755).unwrap();
            // the next start goes on
            let mut next = dir.manifest();
            assert_eq!(finish(&mut next), ["Game"], "{at}");
            assert_eq!(next.entries.len(), usize::from(shared), "{at}");
            if shared {
                assert_eq!(disable(&mut next, 71).unwrap(), [""; 0], "{at}");
            }
            assert_eq!(dir.read("game/dxgi.dll"), ANOTHER, "{at}");
            dir.remove("game/dxgi.dll");
            dir.assert_off(&at);
        }
    }
}

/// A switch that was recorded and never written, then a folder nobody can write: the DLL is still ours afterwards.
#[test]
#[cfg(unix)]
fn a_dll_of_a_failed_switch_that_the_system_does_not_let_go_stays_ours() {
    if dk::fs::is_root() {
        return; // root writes there
    }
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    let entry = &mut manifest.entries[&70];
    entry.will_write(
        "dxgi.dll",
        &dk::fs::sha256(b"ReShade v2"),
        Some(&dk::fs::sha256(b"ReShade v1")),
    );
    manifest.save().unwrap();
    chmod(&dir.at("game"), 0o555).unwrap();
    disable(&mut manifest, 70).unwrap_err();
    chmod(&dir.at("game"), 0o755).unwrap();
    assert_eq!(disable(&mut dir.manifest(), 70).unwrap(), [""; 0]);
    dir.assert_off("off");
}

/// Only "not found" means that nothing is there.
#[test]
#[cfg(unix)]
fn a_path_that_cannot_be_looked_up_is_an_error() {
    let dir = Dir::new();
    assert!(!there(&dir.at("game/none")).unwrap());
    assert_eq!(digest(&dir.at("game/none")).unwrap(), None);
    let below_a_file = dir.at("game/game.exe/none");
    there(&below_a_file).unwrap_err();
    digest(&below_a_file).unwrap_err();
}

/// /proc cannot put a folder on a disk (EINVAL), as some file systems of drives cannot.
#[test]
#[cfg(target_os = "linux")]
fn a_file_system_that_cannot_sync_a_folder_is_no_failure() {
    let folder = std::fs::File::open("/proc").unwrap();
    folder.sync_all().unwrap_err();
    sync_folder(Path::new("/proc")).unwrap();
}

/// What cannot be read is not the user's either.
#[test]
#[cfg(unix)]
fn a_file_that_cannot_be_read_keeps_the_game_in_the_list() {
    if dk::fs::is_root() {
        return; // root reads it
    }
    for name in ["game/dxgi.dll", "cfg/Engine.ini", ENGINE_BACKUP] {
        let dir = Dir::new();
        let mut manifest = dir.manifest();
        dir.enable(&mut manifest).unwrap();
        chmod(&dir.at(name), 0).unwrap();
        let e = disable(&mut manifest, 70).unwrap_err();
        assert!(e.message().contains("Permission denied"), "{name}: {e}");
        chmod(&dir.at(name), 0o644).unwrap();
        assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0], "{name}");
        dir.assert_off(name);
    }
}

#[test]
fn a_folder_in_place_of_a_dll_stays() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    dir.remove("game/dxgi.dll");
    std::fs::create_dir(dir.at("game/dxgi.dll")).unwrap();
    assert_eq!(disable(&mut manifest, 70).unwrap(), ["dxgi.dll"]);
    assert!(dir.at("game/dxgi.dll").is_dir() && manifest.entries.is_empty());
}

/// The files are on their disk before the list forgets them.
#[test]
fn a_folder_is_on_the_disk_before_its_game_leaves_the_list() {
    use crate::tests::DISK;
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    DISK.take();
    disable(&mut manifest, 70).unwrap();
    let disk = DISK.take();
    let last = [dir.at("cfg"), dir.at("game"), PathBuf::new()];
    assert_eq!(disk[disk.len() - 3..], last);
}

/// Two entries that reach one folder by different paths share its files too.
#[test]
#[cfg(unix)]
fn entries_that_reach_a_folder_through_a_link_share_its_files() {
    for (first, last) in [(70, 71), (71, 70)] {
        let dir = Dir::new();
        std::os::unix::fs::symlink(dir.at("game"), dir.at("link")).unwrap();
        let mut manifest = dir.manifest();
        dir.write("game/dxgi.dll", ANOTHER);
        replace(&dir, &mut manifest).unwrap();
        dir.enable_as(&mut manifest, &dir.game(71, "link"), |s| {
            s.engine_ini = None
        })
        .unwrap();
        assert_eq!(disable(&mut manifest, first).unwrap(), [""; 0]);
        assert_eq!(dir.read("game/dxgi.dll"), "ReShade v1", "{first} off");
        assert_eq!(disable(&mut manifest, last).unwrap(), [""; 0]);
        assert_eq!(dir.read("game/dxgi.dll"), ANOTHER, "{last} off");
        dir.remove("game/dxgi.dll");
        dir.assert_off("both off");
    }
}

/// A Steam game and a shortcut to its program, moved to another library: the shortcut leads nowhere, and the game's entry
/// gets what it had on record.
#[test]
fn a_moved_game_takes_over_the_records_of_its_shortcut() {
    for (first, second) in [(71, 70), (70, 71)] {
        for deep in [false, true] {
            let at = format!("{first} on first, deep {deep}");
            let dir = Dir::new();
            let mut manifest = dir.manifest();
            dir.write("game/dxgi.dll", ANOTHER);
            // the program in a subfolder of the Steam game: the shortcut knows only that one
            let (old, new, exe, program) = match deep {
                true => ("lib/Game", "lib2/Game", "bin/game.exe", "lib2/Game/bin"),
                false => ("lib/Game", "lib2/Game", "game.exe", "lib2/Game"),
            };
            let folder = program.replace("lib2", "lib");
            for lib in ["lib/other", "lib2"] {
                std::fs::create_dir_all(dir.at(lib)).unwrap();
            }
            if deep {
                std::fs::create_dir(dir.at(old)).unwrap();
            }
            std::fs::rename(dir.at("game"), dir.at(&folder)).unwrap();
            let steam = dir.game(70, old);
            let shortcut = dir.game(71, &folder);
            for appid in [first, second] {
                let game = if appid == 70 { &steam } else { &shortcut };
                dir.enable_as(&mut manifest, game, |s| {
                    if appid == 70 {
                        s.exe = exe;
                        s.sources.pop(); // no add-on
                        (s.preset, s.choices) = (None, choices(false));
                    }
                    (s.engine_ini, s.replace) = (None, true);
                })
                .unwrap();
            }
            std::fs::rename(dir.at(old), dir.at(new)).unwrap();
            let mut changed = follow_moved(&mut manifest, &[dir.game(70, new)], &dir.0).unwrap();
            changed.sort();
            assert_eq!(changed.len(), 2, "{at}: {changed:?}");
            assert_eq!(changed[0], "Game is no longer installed", "{at}");
            let mut manifest = dir.manifest();
            assert_eq!(manifest.entries.len(), 1, "{at}");
            assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0], "{at}");
            assert_eq!(dir.read(&format!("{program}/dxgi.dll")), ANOTHER, "{at}");
            assert_eq!(
                dir.files(program),
                [COMPILER, "dxgi.dll", "game.exe"],
                "{at}"
            );
        }
    }
}

/// Two games of the library in one folder: both are followed when it moves.
#[test]
fn games_that_share_a_folder_move_together() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    for appid in [70, 71] {
        dir.enable_as(&mut manifest, &dir.game(appid, "game"), |s| {
            s.engine_ini = None;
        })
        .unwrap();
    }
    std::fs::rename(dir.at("game"), dir.at("moved")).unwrap();
    let games = [70, 71].map(|appid| dir.game(appid, "moved"));
    let changed = follow_moved(&mut manifest, &games, &dir.0).unwrap();
    let to = format!("Game moved to {}", dir.text("moved"));
    assert_eq!(changed, [to.as_str(); 2]);
    for appid in [70, 71] {
        assert_eq!(disable(&mut manifest, appid).unwrap(), [""; 0]);
    }
    assert_eq!(dir.files("moved"), [COMPILER, "game.exe"]);
}

#[test]
#[cfg(unix)]
fn a_linked_engine_ini_comes_back_where_the_link_leads() {
    let dir = Dir::new();
    std::fs::create_dir(dir.at("sync")).unwrap();
    std::fs::rename(dir.at("cfg/Engine.ini"), dir.at("sync/Engine.ini")).unwrap();
    std::os::unix::fs::symlink(dir.at("sync/Engine.ini"), dir.at("cfg/Engine.ini")).unwrap();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    assert!(dir.read("sync/Engine.ini").contains("r.HDR=1"));
    assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0]);
    assert!(dir.at("cfg/Engine.ini").is_symlink());
    assert_eq!(dir.read("sync/Engine.ini"), "[Core]\r\na=1\r\n");
    dir.assert_off("off");
}

#[test]
fn a_game_whose_program_folder_was_deleted_can_be_turned_off() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    std::fs::create_dir_all(dir.at("game/bin/x64")).unwrap();
    std::fs::write(dir.at("game/bin/x64/game.exe"), "x").unwrap();
    let game = dir.game(70, "game");
    dir.enable_as(&mut manifest, &game, |s| s.exe = "bin/x64/game.exe")
        .unwrap();
    std::fs::rename(dir.at("game/bin"), dir.at("out")).unwrap();
    #[cfg(unix)]
    {
        // a link that leads nowhere can lead to a card that is out
        std::os::unix::fs::symlink(dir.at("card"), dir.at("game/bin")).unwrap();
        let e = disable(&mut manifest, 70).unwrap_err();
        assert!(e.message().contains("is its SD card in?"), "{e}");
        std::fs::remove_file(dir.at("game/bin")).unwrap();
    }
    assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0]);
    assert!(dir.manifest().entries.is_empty());
    dir.assert_off("off"); // Engine.ini too
}

#[test]
fn a_dll_the_user_put_in_place_of_ours_is_theirs_also_when_it_is_the_new_build() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.enable(&mut manifest).unwrap();
    dir.write("game/dxgi.dll", "ReShade v2");
    dir.write("src/dxgi.dll", "ReShade v2");
    let done = refresh(&mut manifest, |_| Ok(dir.sources()));
    assert_eq!(done, Refreshed::default());
    assert_eq!(disable(&mut manifest, 70).unwrap(), ["dxgi.dll"]);
    assert_eq!(dir.read("game/dxgi.dll"), "ReShade v2");
}

#[test]
fn a_dll_that_is_ours_since_is_not_named_as_the_users() {
    let dir = Dir::new();
    let mut manifest = dir.manifest();
    dir.write("game/dxgi.dll", "ReShade v1"); // the same as ours
    dir.enable(&mut manifest).unwrap();
    dir.remove("game/dxgi.dll");
    dir.enable(&mut manifest).unwrap();
    assert_eq!(disable(&mut manifest, 70).unwrap(), [""; 0]);
    dir.assert_off("off");
}

// ---- generated files ----

use crate::tests::{Scratch, cases};
use proptest::collection::vec;
use proptest::option;
use proptest::prelude::*;
use proptest::sample::select;

/// Lines of one registry key: values with any bytes, Wine's time stamp.
fn key_lines() -> impl Strategy<Value = Vec<Vec<u8>>> {
    let byte = any::<u8>().prop_filter("ends the line", |b| *b != b'\n');
    let value = ("[a-z0-9*]{1,8}", vec(byte, 0..12))
        .prop_map(|(name, rest)| [format!("\"my{name}\"=").as_bytes(), &rest].concat());
    vec(
        prop_oneof![4 => value, 1 => Just(b"#time=1db5a0e".to_vec())],
        0..4,
    )
}

/// The lines of `part` are all in `whole`, in their order.
fn in_order<T: PartialEq>(part: &[T], whole: &[T]) -> bool {
    let mut rest = whole.iter();
    part.iter().all(|l| rest.any(|w| w == l))
}

/// An INI's lines, the keys the plugin sets among them.
fn ini_lines() -> impl Strategy<Value = Vec<String>> {
    let sections = [
        "[GENERAL]",
        " [general] ",
        "[HDR]",
        "[hdr]",
        "[Other]",
        "[Sys",
        "[]",
    ];
    let key = "EnableHDR|enablehdr|r\\.x|R\\.X|EffectSearchPaths|TextureSearchPaths|[A-Za-zż]{1,5}";
    let value = r"([a-z:\\*\x0b\x0c\x1c-\x1e\u{85}\u{2028}\u{2029}]{0,6},?){0,3}";
    vec(
        prop_oneof![
            2 => select(sections.to_vec()).prop_map(str::to_owned),
            4 => (key, " ?= ?", value).prop_map(|(k, eq, v)| format!("{k}{eq}{v}")),
            1 => "[;#] ?EnableHDR=0|no value here",
            1 => Just(String::new()),
        ],
        0..14,
    )
}

/// What a program reading the INI finds: the first such key of the first such section, case ignored.
fn read_ini(text: &str, section: &str, key: &str) -> Option<String> {
    let lower = |t: &str| t.trim().to_lowercase();
    let header = format!("[{}]", lower(section));
    let mut lines = text.lines().skip_while(|l| lower(l) != header);
    lines.next()?;
    lines
        .take_while(|l| !l.trim().starts_with('['))
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| lower(k) == lower(key))
        .map(|(_, v)| v.to_owned())
}

/// A list as ReShade reads it (ini_file.cpp): ",," is a comma inside an element; empty elements left out.
fn read_list(value: &str) -> Vec<String> {
    let mut list = vec![String::new()];
    let mut chars = value.trim_matches([' ', '\t']).chars().peekable();
    while let Some(c) = chars.next() {
        if c == ',' && chars.next_if_eq(&',').is_none() {
            list.push(String::new());
        } else {
            list.last_mut().unwrap().push(c);
        }
    }
    list.retain(|e| !e.is_empty());
    list
}

fn set_values() -> IniValues {
    ini_values(json!({"HDR": {"EnableHDR": "1"}, "/Script/Engine.X": {"r.x": "3", "r.y": "0"}}))
}

proptest! {
    #![proptest_config(cases(64))]

    #[test]
    fn a_wine_setting_comes_and_goes_without_a_trace(
        exe in r"[A-Za-z0-9_ .+()-]{1,10}\.exe",
        dll in select(WINE_APIS.to_vec()),
        before in vec(key_lines(), 0..3),
        own in option::of(key_lines()),
        there in select(vec![None, None, Some("native,builtin"), Some("builtin"), Some("")]),
        after in vec(key_lines(), 0..3),
        blank in any::<bool>(),
    ) {
        let mut text = b"WINE REGISTRY Version 2\n;; All keys relative to \\\\User\n\n".to_vec();
        let mut put = |header: String, lines: &[Vec<u8>]| {
            text.extend(format!("{header} 1700000000\n").bytes());
            text.extend(lines.iter().flat_map(|l| [&l[..], b"\n"].concat()));
            text.extend(if blank { &b"\n"[..] } else { b"" });
        };
        // the same setting for a program of a longer name, and for all programs
        let ours = format!("\"{dll}\"=\"native,builtin\"").into_bytes();
        put(section(&format!("a{exe}")), std::slice::from_ref(&ours));
        put("[Software\\\\Wine\\\\DllOverrides]".into(), std::slice::from_ref(&ours));
        for lines in &before {
            put("[Software\\\\Before]".into(), lines);
        }
        if let Some(own) = &own {
            let mut lines = own.clone();
            lines.push(b"\"other\"=\"native\"".to_vec());
            lines.extend(there.map(|v| format!("\"{dll}\"=\"{v}\"").into_bytes()));
            put(section(&exe).to_uppercase(), &lines); // Wine ignores case
        }
        for lines in &after {
            put("[Software\\\\After]".into(), lines);
        }
        let dir = Scratch::new("registry");
        let reg = dir.file("pfx/user.reg", &text);
        let prefix = s(&dir.0);
        let set = set_dll_override(&prefix, &exe, dll, || Ok(()));
        match there.filter(|_| own.is_some()) {
            Some("native,builtin") => prop_assert!(!set.unwrap()),
            Some(_) => prop_assert!(set.is_err()),
            None => {
                prop_assert!(set.unwrap());
                let lines = registry(&prefix).unwrap();
                let (start, end) = find_section(&lines, &exe).unwrap();
                prop_assert!(lines[start + 1..end].contains(&ours));
                let old: Vec<Vec<u8>> = text.split(|b| *b == b'\n').map(<[u8]>::to_vec).collect();
                prop_assert!(in_order(&old, &lines));
                prop_assert!(!set_dll_override(&prefix, &exe, dll, || Ok(())).unwrap(), "added once");
                remove_dll_override(&prefix, &exe, dll).unwrap();
            }
        }
        let now = std::fs::read(&reg).unwrap();
        prop_assert!(now == text, "{}", String::from_utf8_lossy(&now));
    }

    #[test]
    fn a_damaged_registry_keeps_its_bytes(
        data in vec(prop_oneof![select(b"\n\n[]\"=#\\\r".to_vec()), any::<u8>()], 0..80),
        bad in "[a-z]{0,4}[\"\\\\\\]\n/:é][a-z]{0,4}\\.exe",
    ) {
        let dir = Scratch::new("bad-registry");
        let reg = dir.file("pfx/user.reg", &data);
        let prefix = s(&dir.0);
        prop_assert!(set_dll_override(&prefix, &bad, "d3d10", || Ok(())).is_err());
        remove_dll_override(&prefix, "game.exe", "d3d10").unwrap();
        prop_assert!(std::fs::read(&reg).unwrap() == data);
        prop_assert!(set_dll_override(&prefix, "game.exe", "d3d10", || Ok(())).unwrap());
        remove_dll_override(&prefix, "game.exe", "d3d10").unwrap();
        let after = std::fs::read(&reg).unwrap();
        // at most the line end its last line did not have
        prop_assert!(after == data || after == [&data[..], b"\n"].concat(), "{after:?}");
    }

}

proptest! {
    #![proptest_config(cases(16))]

    /// Whatever the game's and the user's INI files hold, down to a byte order mark alone.
    #[test]
    fn turning_off_gives_any_engine_ini_back(
        mark in select(vec![&b""[..], b"\xff\xfe", b"\xfe\xff", b"\xef\xbb\xbf"]),
        engine in vec(any::<u8>(), 0..60),
        reshade in vec(any::<u8>(), 0..60),
    ) {
        let dir = Dir::new();
        let engine = [mark, &engine].concat();
        std::fs::write(dir.at("cfg/Engine.ini"), &engine).unwrap();
        std::fs::write(dir.at("game/ReShade.ini"), &reshade).unwrap();
        let mut manifest = dir.manifest();
        dir.enable(&mut manifest).unwrap();
        let ini = std::fs::read_to_string(dir.at("game/ReShade.ini")).unwrap();
        prop_assert_eq!(read_ini(&ini, "HDR", "EnableHDR"), Some("1".to_owned()));
        disable(&mut manifest, 70).unwrap();
        prop_assert!(std::fs::read(dir.at("cfg/Engine.ini")).unwrap() == engine);
    }
}

proptest! {
    #![proptest_config(cases(256))]

    #[test]
    fn text_comes_back_from_every_encoding(
        chars in vec(any::<char>(), 0..20),
        bytes in vec(any::<u8>(), 0..40),
    ) {
        let text: String = chars.into_iter().collect();
        let big: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        prop_assert_eq!(&Encoding::Utf16.decode(&[b"\xfe\xff", &big[..]].concat()), &text);
        for (encoding, mark) in [
            (Encoding::Utf16, &b"\xff\xfe"[..]),
            (Encoding::Utf16, b"\xfe\xff"),
            (Encoding::Utf8Bom, b"\xef\xbb\xbf"),
            (Encoding::Utf8, b""),
        ] {
            prop_assert_eq!(&encoding.decode(&encoding.encode(&text)), &text);
            // damaged or cut: readable, and from then on the same
            let read = encoding.decode(&[mark, &bytes].concat());
            prop_assert_eq!(encoding.decode(&encoding.encode(&read)), read);
        }
    }

    #[test]
    fn ini_values_are_set_once_and_the_rest_stays(
        lines in ini_lines(),
        end in select(vec!["\n", "\r\n"]),
    ) {
        let values = set_values();
        let out = with_values(&lines.join(end), &values);
        for (section, keys) in &values {
            for (key, value) in keys {
                let found = read_ini(&out, section, key);
                prop_assert_eq!(found.as_ref(), Some(value), "{}", out);
            }
        }
        prop_assert_eq!(&with_values(&out, &values), &out);
        let name = |l: &str| l.split('=').next().unwrap().trim().to_lowercase();
        let set = ["enablehdr", "r.x", "r.y"];
        let mut kept: Vec<&str> = lines.iter().map(String::as_str).collect();
        kept.retain(|l| !l.is_empty() && !set.contains(&name(l).as_str()));
        prop_assert!(in_order(&kept, &out.lines().collect::<Vec<_>>()), "{}", out);
    }

    #[test]
    fn our_shader_folders_join_the_users(
        lines in ini_lines(),
        end in select(vec!["\n", "\r\n"]),
        dir in select(vec!["/s", "/a,b", "/a,,b,"]),
    ) {
        let out = with_shader_paths(&lines.join(end), dir);
        prop_assert_eq!(&with_shader_paths(&out, dir), &out);
        let before: Vec<&str> = lines.iter().map(String::as_str).collect();
        let after: Vec<&str> = out.lines().collect();
        for (key, folder) in [("EffectSearchPaths", "Shaders"), ("TextureSearchPaths", "Textures")] {
            let ours = format!("{}\\{folder}\\**", wine_path(dir));
            let paths = |lines: &[&str]| -> Vec<String> {
                let lists = lines.iter().filter_map(|l| l.trim_matches(' ').split_once('='));
                lists.filter(|(k, _)| *k == key).flat_map(|(_, v)| read_list(v)).collect()
            };
            let mut found = paths(&after);
            prop_assert!(found.contains(&ours), "{out}");
            found.retain(|p| *p != ours);
            prop_assert_eq!(found, paths(&before));
        }
        let mut kept = before;
        kept.retain(|l| !l.is_empty() && !l.contains("SearchPaths"));
        prop_assert!(in_order(&kept, &after), "{out}");
    }

    #[test]
    fn any_text_takes_the_values_once(
        chars in vec(
            prop_oneof![select("[]=\n\r;GHDR ".chars().collect::<Vec<_>>()), any::<char>()],
            0..60,
        ),
    ) {
        let text: String = chars.into_iter().collect();
        let out = with_values(&text, &set_values());
        prop_assert_eq!(with_values(&out, &set_values()), out);
        let out = with_shader_paths(&text, "/s");
        prop_assert_eq!(with_shader_paths(&out, "/s"), out);
    }
}
