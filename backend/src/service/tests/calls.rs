// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
//! The panel's calls on a Steam library with one game, ReShade installed and no network.
use super::*;
use crate::plugin;
use crate::tests::Running;
use dk::steam::fake::FakeSteam;
use games::tests::pe;

pub struct Rig {
    pub reshade: Rc<Reshade>,
    pub steam: FakeSteam,
    /// the folder of the one game (10, "Game")
    pub game: PathBuf,
    pub dir: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Rig {
    pub fn new(name: &str) -> Self {
        let (dir, mut reshade) = with_addon_build(name);
        let steam = FakeSteam::new();
        let game = steam.app(&steam.root, 10, "Game", "Game");
        steam.file(&game.join("game.exe"), &pe(64, &["d3d11.dll"]));
        reshade.paths.home = steam.home.clone();
        reshade.cancel.cancel(); // every download stops at once
        let rig = Self {
            reshade: Rc::new(reshade),
            steam,
            game,
            dir,
        };
        assert_eq!(rig.run(rig.reshade.clone().scan_games(()))["ok"], true);
        rig
    }

    pub fn run(&self, call: impl Future<Output = Result<Value, Error>>) -> Value {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        tokio::task::LocalSet::new().block_on(&rt, call).unwrap()
    }

    /// What the panel gets for a call of the started plugin.
    pub fn call(&self, method: &str, args: Value) -> Value {
        let ready = dk::rpc::Ready::new();
        ready.set();
        let args = args.as_array().unwrap().clone();
        let plugin = plugin(self.reshade.clone(), ready);
        plugin.call(method, args).unwrap()
    }

    fn enable(&self, exe: &str, api: &str, autohdr: bool, renodx: &str) -> Value {
        self.enable_over(exe, api, autohdr, renodx, false)
    }

    fn enable_over(
        &self,
        exe: &str,
        api: &str,
        autohdr: bool,
        renodx: &str,
        replace: bool,
    ) -> Value {
        self.call(
            "enable_game",
            json!([10, exe, api, autohdr, renodx, replace]),
        )
    }

    fn disable(&self) -> Value {
        self.call("disable_game", json!([10]))
    }

    fn page(&self) -> Value {
        self.call("get_game", json!([10]))
    }

    /// One session of the game; `log`: what ReShade wrote in it.
    fn session(&self, log: Option<&str>) -> Value {
        let _ = std::fs::remove_file(self.game.join(install::LOG));
        self.call("session_started", json!([10]));
        if let Some(log) = log {
            std::fs::write(self.game.join(install::LOG), log).unwrap();
        }
        self.call("session_ended", json!([10]))
    }

    fn files(&self) -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<_> = std::fs::read_dir(&self.game)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                let name = e.file_name().into_string().unwrap();
                (name, std::fs::read(e.path()).unwrap())
            })
            .collect();
        files.sort();
        files
    }
}

fn refused(answer: &Value, why: &str) {
    assert_eq!(answer["ok"], false, "{answer}");
    let error = answer["error"].as_str().unwrap();
    assert!(error.contains(why), "{error:?} does not say {why:?}");
}

#[test]
fn a_game_is_turned_on_and_off() {
    let rig = Rig::new("on-off");
    let before = rig.files();
    let page = rig.page();
    assert_eq!(
        (&page["exe"], &page["bits"], &page["detected_api"]),
        (&json!("game.exe"), &json!(64), &json!("dxgi"))
    );
    assert_eq!(page["enabled"], false);
    let answer = rig.enable("game.exe", "dxgi", false, "");
    assert_eq!(answer["ok"], true, "{answer}");
    let names: Vec<String> = rig.files().into_iter().map(|(n, _)| n).collect();
    assert_eq!(
        names,
        ["ReShade.ini", "d3dcompiler_47.dll", "dxgi.dll", "game.exe"]
    );
    let ini = std::fs::read_to_string(rig.game.join("ReShade.ini")).unwrap();
    let shaders = rig.reshade.shaders_root().to_string_lossy().into_owned();
    let path = format!("Z:{}\\Shaders\\**\r\n", shaders.replace('/', "\\"));
    assert!(ini.contains(&path), "{ini}");
    assert_eq!(rig.page()["enabled"], true);
    let enabled = &rig.reshade.state()["enabled"];
    assert_eq!(
        (&enabled[0]["appid"], &enabled[0]["api"]),
        (&json!(10), &json!("dxgi"))
    );
    // another API: the first one's DLL goes
    assert_eq!(rig.enable("game.exe", "d3d9", false, "")["ok"], true);
    assert!(rig.game.join("d3d9.dll").exists());
    assert!(!rig.game.join("dxgi.dll").exists());

    let answer = rig.disable();
    assert_eq!((&answer["ok"], &answer["kept"]), (&json!(true), &json!([])));
    let mut after = rig.files();
    after.retain(|(n, _)| n != "ReShade.ini"); // the user's settings stay
    assert_eq!(after, before);
    assert_eq!(rig.reshade.state()["enabled"], json!([]));
}

/// The whole way of a game whose folder and program have names of an old archive, not UTF-8 ones.
#[test]
fn a_game_whose_path_is_not_utf_8_works_like_any_other() {
    use std::os::unix::ffi::OsStrExt;
    let rig = Rig::new("not-utf-8");
    let raw = |bytes: &'static [u8]| std::ffi::OsStr::from_bytes(bytes);
    let apps = rig.steam.root.join("steamapps");
    let state =
        b"\"AppState\"\n{\n\"appid\" \"20\"\n\"name\" \"G\xf3ra\"\n\"installdir\" \"G\xf3ra\"\n}\n";
    rig.steam.file(&apps.join("appmanifest_20.acf"), state);
    let folder = apps
        .join("common")
        .join(raw(b"G\xf3ra"))
        .join(raw(b"dane\xb3"));
    let program = pe(64, &["d3d11.dll"]);
    rig.steam.file(&folder.join(raw(b"gra\xb1.exe")), &program);
    rig.steam
        .file(&folder.join("d3dcompiler_47.dll"), b"the game's own");
    let user_reg = apps.join("compatdata/20/pfx/user.reg");
    rig.steam.file(&user_reg, b"WINE REGISTRY Version 2\n");
    let names = || {
        let names = std::fs::read_dir(&folder).unwrap();
        let mut names: Vec<_> = names.map(|e| e.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = names();
    let state = rig.call("scan_games", json!([]))["state"].clone();
    let shown = state["games"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["appid"] == 20);
    assert_eq!(shown.unwrap()["name"], "G\u{fffd}ra");
    let page = rig.call("get_game", json!([20]));
    let exe = page["exe"].clone();
    assert_eq!(
        (&page["ok"], &page["bits"]),
        (&json!(true), &json!(64)),
        "{page}"
    );
    let on = rig.call("enable_game", json!([20, exe, "dxgi", false, ""]));
    assert_eq!(on["ok"], true, "{on}");
    assert_eq!(std::fs::read(folder.join("dxgi.dll")).unwrap(), b"dll");
    assert!(rig.call("get_game", json!([20]))["others"].is_null());
    // the list on the disk is JSON and says the same after a restart
    let list = Manifest::open(rig.reshade.paths.settings_dir.join("manifest.json"));
    assert_eq!(list.entries, rig.reshade.manifest.borrow().entries);
    *rig.reshade.manifest.borrow_mut() = list;
    rig.call("session_started", json!([20]));
    std::fs::write(folder.join(install::LOG), "log").unwrap();
    assert_eq!(rig.call("session_ended", json!([20]))["loaded"], true);
    assert_eq!(rig.call("get_logs", json!([20]))["reshade"], "log");
    let report = rig.call("save_report", json!([]));
    assert_eq!(report["ok"], true, "{report}");
    // still in the list after the library is read again, and an API that needs the prefix
    rig.call("scan_games", json!([]));
    let again = rig.call("enable_game", json!([20, exe, "d3d11", false, ""]));
    assert_eq!(again["ok"], true, "{again}");
    let off = rig.call("disable_game", json!([20]));
    assert_eq!((&off["ok"], &off["kept"]), (&json!(true), &json!([])));
    let mut after = names();
    after.retain(|name| name != "ReShade.ini" && name != install::LOG);
    assert_eq!(after, before);
    let compiler = std::fs::read(folder.join("d3dcompiler_47.dll")).unwrap();
    assert_eq!(compiler, b"the game's own");
}

/// 1.x wrote every folder as it is, also one with characters that look like this version's hidden bytes.
#[test]
fn a_folder_with_private_characters_is_the_one_1_x_wrote() {
    let rig = Rig::new("private");
    let folder = rig.game.join("dane \u{F7E9}\u{F780}");
    rig.steam
        .file(&folder.join("gra \u{F7FF}.exe"), &pe(64, &["d3d11.dll"]));
    let another = "crosire's ReShade version '5.9.2.1758'";
    std::fs::write(folder.join("dxgi.dll"), another).unwrap();
    let exe = "dane \u{F7E9}\u{F780}/gra \u{F7FF}.exe";
    let on = rig.enable_over(exe, "dxgi", false, "", true);
    assert_eq!(on["ok"], true, "{on}");
    let list = rig.reshade.paths.settings_dir.join("manifest.json");
    let saved: Value = serde_json::from_slice(&std::fs::read(&list).unwrap()).unwrap();
    assert_eq!(saved["10"]["target_dir"], folder.to_str().unwrap());
    assert_eq!(saved["10"]["exe"], exe);
    *rig.reshade.manifest.borrow_mut() = Manifest::open(list);
    let off = rig.disable();
    assert_eq!((&off["ok"], &off["kept"]), (&json!(true), &json!([])));
    assert_eq!(
        std::fs::read_to_string(folder.join("dxgi.dll")).unwrap(),
        another
    );
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 3); // with ReShade.ini, which stays
}

/// Asked once for a game: its tool may put the other ReShade back, and turning on again sets it aside again.
#[test]
fn a_reshade_replaced_once_is_not_asked_about_again() {
    let rig = Rig::new("once");
    let dll = rig.game.join("dxgi.dll");
    std::fs::write(rig.game.join("two.exe"), pe(64, &["d3d11.dll"])).unwrap();
    let theirs = "crosire's ReShade version '5.9.2.1758'";
    std::fs::write(&dll, theirs).unwrap();
    refused(
        &rig.enable("game.exe", "dxgi", false, ""),
        "did not put there",
    );
    let answer = rig.enable_over("game.exe", "dxgi", false, "", true);
    assert_eq!(answer["ok"], true, "{answer}");
    for (exe, sha256) in [("game.exe", None), ("two.exe", None), ("two.exe", Some(""))] {
        std::fs::write(&dll, theirs).unwrap();
        if let Some(typed) = sha256 {
            let list = &mut rig.reshade.manifest.borrow_mut().entries;
            list[&10].backups.insert("dxgi.dll".into(), typed.into());
        }
        let answer = rig.enable(exe, "dxgi", false, "");
        assert_eq!(answer["ok"], true, "{exe}: {answer}");
        assert_eq!(std::fs::read(&dll).unwrap(), b"dll", "{exe}");
    }
    assert_eq!(rig.disable()["kept"], json!([]));
    assert_eq!(std::fs::read_to_string(&dll).unwrap(), theirs);
}

/// Steam moves the game to another library, or removes it, while a call waits for a download or for other work.
#[test]
fn a_game_that_went_while_a_call_waited_gets_no_files_at_its_old_place() {
    for (was_on, moved) in [(false, true), (false, false), (true, true)] {
        let at = format!("was on {was_on}, moved {moved}");
        let rig = Rig::new("went");
        let new = rig.steam.library("lib2").join("steamapps/common/Game");
        if was_on {
            assert_eq!(rig.enable("game.exe", "dxgi", false, "")["ok"], true);
        }
        let reshade = rig.reshade.clone();
        let args = (
            10,
            "game.exe".into(),
            "d3d11".into(),
            false,
            "".into(),
            false,
        );
        let went = async {
            let lock = reshade.lock.lock().await;
            let call = tokio::task::spawn_local(reshade.clone().enable_game(args));
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(!call.is_finished());
            std::fs::create_dir_all(new.parent().unwrap()).unwrap();
            std::fs::rename(&rig.game, &new).unwrap();
            if !moved {
                std::fs::remove_dir_all(&new).unwrap();
            }
            drop(lock);
            let error = call.await.unwrap().unwrap_err();
            Ok(json!(error.message()))
        };
        let error = rig.run(went);
        assert!(
            error.as_str().unwrap().contains("not in the game's folder"),
            "{at}: {error}"
        );
        assert!(!rig.game.exists(), "{at}");
        let entries = rig.reshade.manifest.borrow().entries.len();
        assert_eq!(
            entries,
            usize::from(was_on),
            "{at}: what is in the moved folder stays known"
        );
    }
}

/// Turned off, or set up in another way, while a call waited for its download: the newer choice stays.
#[test]
fn a_change_that_waited_does_not_undo_a_newer_one() {
    for newer in ["off", "d3d11", "a session"] {
        let rig = Rig::new("newer-choice");
        assert_eq!(rig.enable("game.exe", "dxgi", false, "")["ok"], true);
        rig.call("session_started", json!([10]));
        let reshade = rig.reshade.clone();
        let enable = |api: &str| {
            let args = (10, "game.exe".into(), api.into(), false, "".into(), false);
            tokio::task::spawn_local(reshade.clone().enable_game(args))
        };
        let error = rig.run(async {
            let lock = reshade.lock.lock().await;
            // both wait, the newer one first in line: as after a download that took longer
            let first = match newer {
                "off" => tokio::task::spawn_local(reshade.clone().disable_game((10,))),
                "a session" => tokio::task::spawn_local(reshade.clone().session_ended((10,))),
                api => enable(api),
            };
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            let late = enable("d3d9");
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(!first.is_finished() && !late.is_finished());
            drop(lock);
            assert_eq!(first.await.unwrap()?["ok"], true);
            Ok(json!(
                late.await.unwrap().err().map(|e| e.message().to_owned())
            ))
        });
        // a session counted meanwhile is no other choice
        let made = newer == "a session";
        let refused = error.as_str().is_some_and(|e| e.contains("meanwhile"));
        assert_eq!((error.is_null(), refused), (made, !made), "{error}");
        assert_eq!(rig.game.join("d3d9.dll").exists(), made, "{newer}");
        assert_eq!(rig.game.join("d3d11.dll").exists(), newer == "d3d11");
    }
}

/// The same between the last scan and turning off: the files that went with the game are taken out of its new folder.
#[test]
fn a_game_moved_since_the_scan_is_turned_off_where_it_is() {
    let rig = Rig::new("moved-off");
    let before = rig.files();
    assert_eq!(rig.enable("game.exe", "dxgi", false, "")["ok"], true);
    let lib = rig.steam.library("lib2");
    for part in ["common/Game", "appmanifest_10.acf"] {
        let new = lib.join("steamapps").join(part);
        std::fs::create_dir_all(new.parent().unwrap()).unwrap();
        std::fs::rename(rig.steam.root.join("steamapps").join(part), new).unwrap();
    }
    assert_eq!(rig.disable(), json!({"ok": true, "kept": []}));
    assert!(rig.reshade.manifest.borrow().entries.is_empty());
    let left = std::fs::read_dir(lib.join("steamapps/common/Game")).unwrap();
    let mut left: Vec<_> = left.map(|e| e.unwrap().file_name()).collect();
    left.retain(|name| name != install::INI);
    assert_eq!(left.len(), before.len(), "{left:?}");
}

/// A game moved while the menu was not opened, then a plugin update that brings a newer ReShade.
#[test]
fn an_update_at_the_start_reaches_a_game_that_moved() {
    let rig = Rig::new("moved-update");
    assert_eq!(rig.enable("game.exe", "dxgi", false, "")["ok"], true);
    let newest = release::fallback();
    for bits in [32, 64] {
        let dll = format!("{newest}-addon/ReShade{bits}.dll");
        rig.steam
            .file(&rig.reshade.reshade_root().join(dll), b"newest");
    }
    rig.reshade.release.borrow_mut().checked_at = Some(now());
    let lib = rig.steam.library("lib2");
    for part in ["common/Game", "appmanifest_10.acf"] {
        let new = lib.join("steamapps").join(part);
        std::fs::create_dir_all(new.parent().unwrap()).unwrap();
        std::fs::rename(rig.steam.root.join("steamapps").join(part), new).unwrap();
    }
    rig.run(async {
        rig.reshade.start_tasks();
        let tasks = rig.reshade.tasks.take();
        for task in tasks {
            task.await.unwrap();
        }
        Ok(Value::Null)
    });
    assert_eq!(rig.reshade.installed().as_deref(), Some(newest));
    assert_eq!(rig.reshade.state()["job"], json!({"task": "", "error": ""}));
    let dll = lib.join("steamapps/common/Game/dxgi.dll");
    assert_eq!(std::fs::read(dll).unwrap(), b"newest");
}

/// Decky stopped during the download of another build or version, with the setting saved already.
#[test]
fn a_start_finishes_a_switch_that_was_cut_off() {
    let of_65 = json!({"version": "6.5.1", "addon": true});
    for (settings, damaged, want) in [
        (json!({"version": "6.5.1", "addon": false}), false, "6.5.1"),
        (
            json!({"version": "6.4.1", "addon": true}),
            false,
            "6.4.1-addon",
        ),
        // the same choice, no choice of the build that can be read, or no list of games: as it was
        (of_65.clone(), false, "6.5.1-addon"),
        (json!({"version": "6.5.1"}), false, "6.5.1-addon"),
        (
            json!({"version": "6.4.1", "addon": true}),
            true,
            "6.5.1-addon",
        ),
    ] {
        let rig = Rig::new("cut-switch");
        assert_eq!(rig.enable("game.exe", "dxgi", false, "")["ok"], true);
        for build in ["6.5.1", "6.4.1-addon", "6.5.1-addon"] {
            for bits in [32, 64] {
                let dll = format!("{build}/ReShade{bits}.dll");
                let dll = rig.reshade.reshade_root().join(dll);
                rig.steam.file(&dll, build.as_bytes());
            }
        }
        std::fs::write(rig.game.join("dxgi.dll"), "dll").unwrap();
        rig.steam.file(
            &rig.reshade.settings_path(),
            settings.to_string().as_bytes(),
        );
        rig.reshade.save_release().unwrap();
        rig.reshade.start();
        if damaged {
            rig.reshade.manifest.borrow_mut().problem = "damaged".into();
        }
        rig.run(async {
            rig.reshade.start_tasks();
            let tasks = rig.reshade.tasks.take();
            for task in tasks {
                task.await.unwrap();
            }
            Ok(Value::Null)
        });
        let state = rig.reshade.state();
        assert_eq!(state["job"], json!({"task": "", "error": ""}), "{settings}");
        let release = rig.reshade.release.borrow();
        let version = release.version.as_deref().unwrap();
        let used = release::variant(version, release.addon.unwrap());
        assert_eq!(used, want, "{settings}, damaged {damaged}");
        let game = std::fs::read_to_string(rig.game.join("dxgi.dll")).unwrap();
        let moved = want != "6.5.1-addon";
        assert_eq!(game, if moved { want } else { "dll" }, "{settings}");
    }
}

/// The settings file was lost, or a switch to the add-on build cut off: some online games do not allow that build, so it
/// comes into the games only when it is picked, also after another setting is saved.
#[test]
fn no_start_puts_the_add_on_build_into_games_with_the_standard_one() {
    for saved in [None, Some(json!({"version": "6.5.1", "addon": true}))] {
        let rig = Rig::new("standard");
        for bits in [32, 64] {
            let dll = rig.reshade.reshade_root();
            let dll = dll.join(format!("6.5.1/ReShade{bits}.dll"));
            rig.steam.file(&dll, b"standard");
        }
        rig.reshade.release.borrow_mut().addon = Some(false);
        rig.reshade.save_release().unwrap();
        if let Some(saved) = &saved {
            let path = rig.reshade.settings_path();
            rig.steam.file(&path, saved.to_string().as_bytes());
        }
        assert_eq!(rig.enable("game.exe", "dxgi", false, "")["ok"], true);
        for start in 1..=2 {
            rig.reshade.start();
            rig.run(async {
                rig.reshade.start_tasks();
                for task in rig.reshade.tasks.take() {
                    task.await.unwrap();
                }
                Ok(Value::Null)
            });
            let at = format!("{saved:?}, start {start}");
            let state = rig.reshade.state();
            assert_eq!(state["job"], json!({"task": "", "error": ""}), "{at}");
            assert_eq!(state["reshade"]["addon"], false, "{at}");
            assert_eq!(
                state["settings"]["addon"], false,
                "{at}: what the games have"
            );
            let dll = std::fs::read(rig.game.join("dxgi.dll")).unwrap();
            assert_eq!(dll, b"standard", "{at}");
            let answer = rig.call("set_setting", json!(["use_launch_options", start == 1]));
            assert_eq!(answer["ok"], true, "{at}: {answer}");
        }
    }
}

/// Removed from Steam with its folder left behind: still listed with its name, and turned off by its App ID.
#[test]
fn a_game_that_left_the_library_can_be_turned_off() {
    let rig = Rig::new("left-library");
    let before = rig.files().len();
    assert_eq!(rig.enable("game.exe", "dxgi", false, "")["ok"], true);
    std::fs::remove_file(rig.steam.root.join("steamapps/appmanifest_10.acf")).unwrap();
    let state = rig.call("scan_games", json!([]))["state"].clone();
    assert_eq!(state["games"], json!([]));
    assert_eq!(state["enabled"][0]["name"], "Game");
    assert_eq!(rig.disable(), json!({"ok": true, "kept": []}));
    let mut left = rig.files();
    left.retain(|(name, _)| name != install::INI);
    assert_eq!(left.len(), before, "{left:?}");
}

#[test]
fn turning_off_names_the_file_the_user_changed() {
    let rig = Rig::new("kept");
    let dll = rig.game.join("dxgi.dll");
    assert_eq!(rig.enable("game.exe", "dxgi", false, "")["ok"], true);
    std::fs::write(&dll, "mine").unwrap();
    assert_eq!(rig.disable(), json!({"ok": true, "kept": ["dxgi.dll"]}));
    assert_eq!(std::fs::read(&dll).unwrap(), b"mine");
}

#[test]
fn another_reshade_is_shown_and_replaced_only_when_asked() {
    let rig = Rig::new("another");
    let dll = rig.game.join("dxgi.dll");
    let theirs = "MZ crosire's ReShade version '5.9.2.1758' (64-bit) loaded";
    assert!(rig.page().get("others").is_none());
    std::fs::write(&dll, theirs).unwrap();
    std::fs::write(rig.game.join("two.exe"), pe(64, &["d3d11.dll"])).unwrap();
    let before = rig.files();
    let found = json!([{"api": "dxgi", "reshade": true, "version": "5.9.2"}]);
    assert_eq!(rig.page()["others"], found);
    let answer = rig.enable("game.exe", "dxgi", false, "");
    refused(&answer, "a ReShade that DeckyReshade did not put there");
    assert_eq!(rig.files(), before);
    let answer = rig.enable_over("game.exe", "dxgi", false, "", true);
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(std::fs::read(&dll).unwrap(), b"dll");
    assert!(rig.page().get("others").is_none());
    // another choice turns the game off and on again: not asked twice
    let answer = rig.enable("two.exe", "dxgi", false, "");
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(std::fs::read(&dll).unwrap(), b"dll");
    assert_eq!(rig.disable()["kept"], json!([]));
    let mut after = rig.files();
    after.retain(|(n, _)| n != "ReShade.ini");
    assert_eq!(after, before);

    // a game set up whose file is replaced by something else, ReShade or not
    std::fs::remove_file(&dll).unwrap();
    assert_eq!(rig.enable("game.exe", "dxgi", false, "")["ok"], true);
    std::fs::write(&dll, "a mod").unwrap();
    let found = json!([{"api": "dxgi", "reshade": false, "version": ""}]);
    assert_eq!(rig.page()["others"], found);
}

#[test]
fn the_panel_replaces_another_reshade_only_with_a_plain_true() {
    let rig = Rig::new("plain-true");
    let dll = rig.game.join("dxgi.dll");
    std::fs::write(&dll, "crosire's ReShade version '5.9.2.1758'").unwrap();
    let before = rig.files();
    let args = json!([10, "game.exe", "dxgi", false, ""]);
    let enable = |replace: Option<Value>| {
        let mut args = args.clone();
        args.as_array_mut().unwrap().extend(replace);
        rig.call("enable_game", args)
    };
    for replace in [None, Some(json!(false))] {
        refused(&enable(replace.clone()), "did not put there");
        assert_eq!(rig.files(), before, "{replace:?}");
    }
    // of another kind: not run at all
    for replace in [Value::Null, json!(1), json!("true")] {
        refused(&enable(Some(replace.clone())), dk::rpc::UNEXPECTED);
        assert_eq!(rig.files(), before, "{replace:?}");
    }
    let answer = enable(Some(json!(true)));
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(std::fs::read(&dll).unwrap(), b"dll");
    let state = rig.call("get_state", json!([]))["state"].clone();
    assert_eq!(state["enabled"][0]["appid"], 10);
}

#[test]
fn a_replaced_reshade_stays_aside_until_the_game_is_off() {
    let rig = Rig::new("aside");
    std::fs::create_dir_all(rig.game.join("sub")).unwrap();
    std::fs::write(rig.game.join("sub/two.exe"), pe(64, &["d3d11.dll"])).unwrap();
    let theirs = "crosire's ReShade version '5.9.2.1758'";
    let backup = "dxgi.dll.deckyreshade-backup";
    std::fs::write(rig.game.join("dxgi.dll"), theirs).unwrap();
    let dlls = || -> Vec<String> {
        let names = std::fs::read_dir(&rig.game).unwrap();
        let names = names.map(|e| e.unwrap().file_name().into_string().unwrap());
        let mut names: Vec<_> = names
            .filter(|n| n.starts_with("d3d11") || n.starts_with("dxgi"))
            .collect();
        names.sort();
        names
    };
    let answer = rig.enable_over("game.exe", "dxgi", false, "", true);
    assert_eq!(answer["ok"], true, "{answer}");
    for (api, there) in [
        ("d3d11", ["d3d11.dll", backup]),
        ("dxgi", ["dxgi.dll", backup]),
        ("d3d11", ["d3d11.dll", backup]),
    ] {
        let answer = rig.enable("game.exe", api, false, "");
        assert_eq!(answer["ok"], true, "{api}: {answer}");
        assert_eq!(dlls(), there, "{api}");
        assert_eq!(std::fs::read(rig.game.join(there[0])).unwrap(), b"dll");
        assert_eq!(
            std::fs::read_to_string(rig.game.join(backup)).unwrap(),
            theirs
        );
        assert!(rig.page().get("others").is_none(), "{api}");
    }
    let back = || {
        assert_eq!(dlls(), ["dxgi.dll"]);
        let dll = std::fs::read_to_string(rig.game.join("dxgi.dll")).unwrap();
        assert_eq!(dll, theirs);
    };
    assert_eq!(rig.disable()["kept"], json!([]));
    back();
    // a program in another folder: this one is left as it was
    rig.enable_over("game.exe", "dxgi", false, "", true);
    assert_eq!(rig.enable("sub/two.exe", "d3d11", false, "")["ok"], true);
    back();
}

#[test]
fn a_change_that_another_reshade_stops_leaves_the_game_on() {
    let rig = Rig::new("stopped");
    let dll = rig.game.join("dxgi.dll");
    std::fs::create_dir_all(rig.game.join("sub")).unwrap();
    for exe in ["two.exe", "sub/three.exe"] {
        std::fs::write(rig.game.join(exe), pe(64, &["d3d11.dll"])).unwrap();
    }
    assert_eq!(rig.enable("game.exe", "dxgi", false, "")["ok"], true);
    std::fs::write(&dll, "crosire's ReShade version '5.9.2.1758'").unwrap();
    let entries = rig.reshade.manifest.borrow().entries.clone();
    let answer = rig.enable("two.exe", "dxgi", false, "");
    refused(&answer, "did not put there");
    assert_eq!(rig.reshade.manifest.borrow().entries, entries);
    assert_eq!(
        rig.enable_over("two.exe", "dxgi", false, "", true)["ok"],
        true
    );
    // asked for this folder's file, not for another folder's
    let second = rig.game.join("sub/dxgi.dll");
    std::fs::write(&second, "crosire's ReShade version '6.1.0.1'").unwrap();
    let answer = rig.enable("sub/three.exe", "dxgi", false, "");
    refused(&answer, "did not put there");
    assert_eq!(rig.page()["exe"], "two.exe");
    assert!(std::fs::read(&second).unwrap().starts_with(b"crosire"));
}

#[test]
fn a_game_changes_between_its_64_bit_and_32_bit_program() {
    let rig = Rig::new("bitness");
    std::fs::write(rig.game.join("old.exe"), pe(32, &["d3d11.dll"])).unwrap();
    for (bits, data) in [(32, "32-bit build"), (64, "64-bit build")] {
        let root = rig.reshade.reshade_root();
        std::fs::write(release::dll_path(&root, "6.5.1", true, bits), data).unwrap();
    }
    for (exe, data) in [
        ("game.exe", "64-bit build"),
        ("old.exe", "32-bit build"),
        ("game.exe", "64-bit build"),
    ] {
        let answer = rig.enable(exe, "dxgi", false, "");
        assert_eq!(answer["ok"], true, "{exe}: {answer}");
        assert_eq!(
            std::fs::read_to_string(rig.game.join("dxgi.dll")).unwrap(),
            data
        );
        // opened without a pick, the page is on the program the game is on with, offered once and in its place
        let page = rig.page();
        assert_eq!(page["exe"], exe);
        let offered = page["candidates"].as_array().unwrap().iter();
        let offered: Vec<_> = offered.map(|c| c["exe"].as_str().unwrap()).collect();
        assert_eq!(offered, ["game.exe", "old.exe"], "on with {exe}");
    }
}

#[test]
fn the_page_shows_the_picked_mod_with_its_author_and_source() {
    let rig = Rig::new("mod-view");
    std::fs::write(rig.game.join("old.exe"), pe(32, &["d3d11.dll"])).unwrap();
    let saved = json!([{
        "name": "Alpha", "maintainer": "Ann", "status": "working", "note": "Set HDR on",
        "page": "https://www.nexusmods.com/a/1",
        "files": {"64": "https://mqhaji.github.io/renodx/a.addon64",
                  "32": "https://clshortfuse.github.io/renodx/a.addon32"},
    }]);
    rig.reshade.renodx.borrow_mut().mods = crate::renodx::saved(&saved);
    for (exe, host) in [
        ("game.exe", "github.com/mqhaji"),
        ("old.exe", "github.com/clshortfuse"),
    ] {
        let page = rig.call("get_game", json!([10, exe, "Alpha"]));
        let shown = json!({
            "name": "Alpha", "maintainer": "Ann", "status": "working", "note": "Set HDR on",
            "page": "https://www.nexusmods.com/a/1", "files": ["32", "64"], "host": host,
        });
        assert_eq!(page["renodx"]["mod"], shown, "{exe}");
    }
    // a picked mod that has left the list: the matched one, and none when nothing matches
    let shown = || rig.call("get_game", json!([10, "", "Gone"]))["renodx"]["mod"].clone();
    assert_eq!(shown(), Value::Null);
    let alpha = rig.reshade.renodx.borrow().mods[0].clone();
    rig.reshade.renodx_match.borrow_mut().insert(10, alpha);
    assert_eq!(shown()["name"], "Alpha");
}

#[test]
fn a_switch_names_the_games_it_did_not_reach() {
    let note = |failed: &[&str], left: &[&str]| {
        let done = install::Refreshed {
            updated: 1,
            failed: failed.iter().map(|&f| f.into()).collect(),
            left: left.iter().map(|&l| l.into()).collect(),
        };
        jobs::switch_note("6.9.0", &done)
    };
    assert_eq!(note(&[], &[]), "");
    let failed = note(&["A (disk full)"], &[]);
    assert!(failed.ends_with(
        "the old one: A (disk full). Turn ReShade off and on again there, then AutoHDR or the RenoDX mod if the game \
         used one."
    ));
    let both = note(&["A (disk full)"], &["B", "C"]);
    assert!(both.starts_with(&failed), "{both}");
    assert!(both.contains("not the plugin's: B, C. "), "{both}");
}

#[test]
fn the_panel_is_told_which_games_a_switch_left_out() {
    let rig = Rig::new("left-out");
    let offer = |build: &str| {
        for bits in [32, 64] {
            let dll = format!("{build}/ReShade{bits}.dll");
            rig.steam
                .file(&rig.reshade.reshade_root().join(dll), build.as_bytes());
        }
    };
    offer("6.4.1-addon");
    let dll = rig.game.join("dxgi.dll");
    rig.enable("game.exe", "dxgi", false, "");
    std::fs::write(&dll, "a mod").unwrap();
    let answer = rig.call("set_version", json!(["6.4.1"]));
    assert_eq!(answer["ok"], true, "{answer}");
    let told =
        "Not updated to ReShade 6.4.1, because their ReShade file is not the plugin's: Game.";
    let state = rig.call("get_state", json!([]))["state"].clone();
    for job in [&answer["state"]["job"], &state["job"]] {
        assert_eq!(job["task"], "");
        assert!(job["error"].as_str().unwrap().starts_with(told), "{job}");
    }
    assert_eq!(std::fs::read(&dll).unwrap(), b"a mod");

    // every game reached: nothing to say, and what the job already had to say stays
    rig.disable();
    std::fs::remove_file(&dll).unwrap();
    rig.enable("game.exe", "dxgi", false, "");
    offer("6.9.1");
    *rig.reshade.note.borrow_mut() = "said before".into();
    rig.run(async {
        rig.reshade.switch_build("6.9.1", false).await?;
        Ok(Value::Null)
    });
    assert_eq!(std::fs::read(&dll).unwrap(), b"6.9.1");
    assert_eq!(*rig.reshade.note.borrow(), "said before");
}

#[test]
fn a_refused_turn_on_says_why_and_touches_nothing() {
    let rig = Rig::new("refused");
    let outside = rig.steam.home.join("outside.exe");
    rig.steam.file(&outside, &pe(64, &[]));
    std::os::unix::fs::symlink(&outside, rig.game.join("link.exe")).unwrap();
    rig.steam.file(&rig.game.join("text.exe"), b"not a program");
    let saved = json!({"mods": [
        {"name": "Link only", "files": {}},
        {"name": "Unreal", "files": {"64": "https://mqhaji.github.io/renodx/a.addon64"},
         "engine_ini": {"SystemSettings": {"r.AllowHDR": "1"}}},
    ]});
    rig.steam
        .file(&rig.reshade.renodx_path(), saved.to_string().as_bytes());
    *rig.reshade.renodx.borrow_mut() = RenodxList::load(&rig.reshade.renodx_path());
    let before = rig.files();
    let game = "game.exe";
    for (exe, api, hdr, renodx, why) in [
        (game, "vulkan", false, "", "Vulkan games are not supported"),
        (game, "d3d9", true, "", "AutoHDR needs the add-on build"),
        (
            game,
            "dxgi",
            false,
            "Gone",
            "no longer in the list; refresh it (ReShade version page)",
        ),
        (game, "dxgi", true, "Link only", "not both"),
        (game, "dxgi", false, "Link only", "no direct download"),
        (
            game,
            "dxgi",
            false,
            "Unreal",
            "Unreal Engine folders are not where",
        ),
        (
            "../../../../../../outside.exe",
            "dxgi",
            false,
            "",
            "not in the game's folder",
        ),
        ("link.exe", "dxgi", false, "", "not in the game's folder"),
        ("gone.exe", "dxgi", false, "", "not in the game's folder"),
        ("text.exe", "dxgi", false, "", "not a Windows executable"),
        (game, "opengl32", false, "", "Start the game once first"),
    ] {
        refused(&rig.enable(exe, api, hdr, renodx), why);
    }
    rig.reshade.games.borrow_mut()[0].appid = 11; // gone from the library
    refused(&rig.enable(game, "dxgi", false, ""), "Game not found");
    rig.reshade.games.borrow_mut()[0].appid = 10;
    // the standard build
    let root = rig.reshade.reshade_root();
    std::fs::rename(root.join("6.5.1-addon"), root.join("6.5.1")).unwrap();
    rig.reshade.release.borrow_mut().addon = Some(false);
    refused(
        &rig.enable(game, "dxgi", true, ""),
        "AutoHDR needs the add-on build",
    );
    refused(
        &rig.enable(game, "dxgi", false, "Link only"),
        "RenoDX needs the add-on build (ReShade version page)",
    );
    std::fs::remove_dir_all(root.join("6.5.1")).unwrap();
    refused(&rig.enable(game, "dxgi", false, ""), "Set up ReShade first");
    assert_eq!(rig.files(), before);
    assert!(rig.reshade.manifest.borrow().entries.is_empty());
}

#[test]
fn an_opengl_game_gets_a_wine_setting_only_while_it_is_closed() {
    let rig = Rig::new("wine");
    let prefix = rig.steam.root.join("steamapps/compatdata/10");
    let reg = prefix.join("pfx/user.reg");
    rig.steam.file(&reg, b"WINE REGISTRY Version 2\n");
    let now = || (rig.files(), std::fs::read_to_string(&reg).unwrap());
    let before = now();
    for (name, value) in [
        ("STEAM_COMPAT_DATA_PATH", prefix.clone()),
        ("WINEPREFIX", prefix.join("pfx")),
    ] {
        let game = Running::new("sh", (name, value.to_str().unwrap()));
        let answer = rig.enable("game.exe", "opengl32", false, "");
        drop(game);
        refused(&answer, "close the game first");
        assert_eq!(now(), before, "{name}");
    }
    assert_eq!(rig.enable("game.exe", "opengl32", false, "")["ok"], true);
    let text = now().1;
    assert!(text.contains("\"opengl32\"=\"native,builtin\""), "{text}");
    // the same choices again take nothing out first, so the game may run
    let on = now();
    let game = Running::new("sh", ("STEAM_COMPAT_DATA_PATH", prefix.to_str().unwrap()));
    let answer = rig.enable("game.exe", "opengl32", false, "");
    drop(game);
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(now(), on);
    assert_eq!(rig.disable()["ok"], true);
    assert_eq!(now().1, before.1);
    // with launch options Wine is the user's
    rig.reshade.settings.borrow_mut().use_launch_options = true;
    assert_eq!(rig.enable("game.exe", "opengl32", false, "")["ok"], true);
    assert_eq!(now().1, before.1);
}

#[test]
fn reshade_missing_twice_in_a_row_is_worth_a_warning() {
    let rig = Rig::new("sessions");
    assert_eq!(rig.session(None)["managed"], false);
    rig.enable("game.exe", "dxgi", false, "");
    let quiet = |answer: Value, loaded: bool| {
        assert_eq!(answer["loaded"], loaded, "{answer}");
        assert!(answer.get("warning").is_none(), "{answer}");
    };
    quiet(rig.session(None), false);
    quiet(rig.session(Some("log")), true);
    quiet(rig.session(None), false); // counted from zero again
    let answer = rig.session(None);
    let warning = answer["warning"].as_str().unwrap();
    assert!(
        warning.contains("did not start in Game twice in a row"),
        "{warning}"
    );
    assert!(
        warning.contains("\"Use launch options\" (ReShade version page)"),
        "{warning}"
    );
    // an end without a start (the plugin was restarted meanwhile) proves nothing
    let ended = rig.call("session_ended", json!([10]));
    assert_eq!(
        (&ended["managed"], ended.get("loaded")),
        (&json!(true), None)
    );
}

#[test]
fn autohdr_left_in_sdr_is_said_once() {
    for (line, why) in [
        (
            "[AutoHDR] no HDR support",
            "ran without HDR: HDR is off in Steam's display settings, or this screen has no HDR.",
        ),
        ("[AutoHDR] anything else", "could not switch Game to HDR"),
    ] {
        let rig = Rig::new("hdr-session");
        rig.enable("game.exe", "dxgi", false, "");
        rig.reshade.manifest.borrow_mut().entries[&10]
            .choices
            .autohdr = true;
        let log = format!("x | INFO | {line}\n");
        let first = rig.session(Some(&log));
        assert_eq!(first["loaded"], true);
        assert!(first["warning"].as_str().unwrap().contains(why), "{first}");
        assert!(rig.session(Some(&log)).get("warning").is_none());
    }
}

#[test]
fn downloaded_files_stay_while_a_game_uses_them() {
    let rig = Rig::new("remove");
    rig.enable("game.exe", "dxgi", false, "");
    let remove = || rig.call("remove_data", json!([]));
    let answer = remove();
    refused(&answer, "Turn ReShade off in all games first");
    let state = &answer["state"];
    assert_eq!(state["job"], json!({"task": "", "error": answer["error"]}));
    assert_eq!(state["reshade"]["installed"], "6.5.1");
    rig.disable();
    let answer = remove();
    assert_eq!(answer["ok"], true, "{answer}");
    let state = &answer["state"];
    assert_eq!(state["job"], json!({"task": "", "error": ""}));
    assert_eq!(state["reshade"]["installed"], Value::Null);
}

#[test]
fn a_switch_that_cannot_download_puts_the_setting_back() {
    let rig = Rig::new("switch-fails");
    rig.enable("game.exe", "dxgi", false, "");
    let before = rig.files();
    let version = |v: &str| rig.call("set_version", json!([v]));
    let setting = |k: &str, v: bool| rig.call("set_setting", json!([k, v]));
    refused(&version("6.4.1"), "could not be downloaded");
    refused(&setting("addon", false), "could not be downloaded");
    refused(&version("1.0.0"), "not offered");
    refused(&setting("x", true), "Unknown setting");
    let saved = Settings::load(&rig.reshade.settings_path()).view();
    assert_eq!(saved, Settings::default().view());
    assert_eq!(rig.reshade.state()["settings"], saved);
    assert_eq!(rig.reshade.installed().as_deref(), Some("6.5.1"));
    assert_eq!(rig.files(), before);
    rig.reshade.unload();
    refused(&version("6.4.1"), "stopping");
}

#[test]
fn the_first_setup_downloads_the_default_and_the_required_packages() {
    let rig = Rig::new("first-setup");
    std::fs::create_dir_all(rig.reshade.shaders_root()).unwrap();
    for (default, required) in [(true, false), (false, true), (false, false)] {
        *rig.reshade.packages.borrow_mut() = Some(vec![Package {
            id: "one".into(),
            name: "One".into(),
            url: "https://github.com/crosire/reshade-shaders/archive/slim.zip".into(),
            default,
            required,
            ..Default::default()
        }]);
        let answer = rig.call("setup", json!([true, "6.5.1", false]));
        if default || required {
            refused(&answer, "One could not be downloaded: cancelled");
        } else {
            assert_eq!(answer["ok"], true, "{answer}");
        }
    }
}

#[test]
fn a_start_clears_cut_downloads_and_trusts_no_saved_link() {
    let rig = Rig::new("start");
    let data = &rig.reshade.paths.data_dir;
    let cut = [
        "reshade/6.8.0.part/setup.exe",
        "shaders/.a.part/package.zip",
        "renodx/a.addon64.abc.new",
        // unpacked, and cut off while its files were moved in
        "shaders/.b.part/files/Shaders/b.fx",
    ];
    for name in cut {
        rig.steam.file(&data.join(name), b"x");
    }
    rig.steam.file(
        &data.join("shaders/.b.part/unpacked.json"),
        br#"["Shaders/b.fx"]"#,
    );
    rig.steam.file(&data.join("renodx/a.addon64"), b"x");
    let good = "https://mqhaji.github.io/renodx/a.addon64";
    let files = json!({"64": good, "32": "https://eve.example/a.addon32"});
    let saved = json!({"mods": [{"name": "A", "files": files}]});
    rig.steam
        .file(&data.join("renodx.json"), saved.to_string().as_bytes());
    rig.reshade.start();
    assert_eq!(cut.map(|name| data.join(name).exists()), [false; 4]);
    assert!(data.join("shaders/Shaders/b.fx").exists());
    assert_eq!(shaders::installed(&data.join("shaders")), ["b"]);
    assert!(data.join("renodx/a.addon64").exists());
    let mods = json!(rig.reshade.renodx.borrow().mods);
    assert_eq!(mods[0]["files"], json!({"64": good}));
}

#[test]
fn with_a_damaged_list_of_games_nothing_is_changed() {
    let rig = Rig::new("damaged");
    let path = rig.reshade.paths.settings_dir.join("manifest.json");
    // an entry without its files: what was put into the game is unknown
    rig.steam
        .file(&path, br#"{"10": {"name": "Game", "target_dir": "/x"}}"#);
    *rig.reshade.manifest.borrow_mut() = Manifest::open(path);
    rig.reshade.start();
    let before = rig.files();
    refused(&rig.enable("game.exe", "dxgi", false, ""), "is damaged");
    refused(&rig.disable(), "is damaged");
    refused(&rig.call("remove_data", json!([])), "is damaged");
    assert!(rig.reshade.reshade_root().join("6.5.1-addon").is_dir());
    assert_eq!(rig.files(), before);
}

#[test]
fn logs_come_only_from_the_game_and_a_report_names_no_account() {
    let rig = Rig::new("logs");
    let home = rig.steam.home.to_string_lossy().into_owned();
    rig.steam
        .file(&rig.steam.home.join(install::LOG), b"not the game's");
    let text = format!("Loading {home}/a.fx");
    rig.steam
        .file(&rig.game.join(install::LOG), text.as_bytes());
    let log = |exe: &str| {
        let answer = rig.call("get_logs", json!([10, exe]));
        answer["reshade"].as_str().unwrap().to_owned()
    };
    assert_eq!(log("game.exe"), text);
    assert_eq!(log("../../../../../../x.exe"), "");
    rig.enable("game.exe", "dxgi", false, "");
    let saved = rig.call("save_report", json!([]));
    let path = saved["path"].as_str().unwrap();
    assert!(path.starts_with(&format!("{home}/")), "{saved}");
    let report = std::fs::read_to_string(path).unwrap();
    assert!(report.contains("Loading ~/a.fx"), "{report}");
    assert!(report.contains("6.5.1 addon=True"), "{report}");
    assert!(!report.contains(&home), "{report}");
}

#[test]
fn a_native_game_is_not_supported() {
    let rig = Rig::new("native");
    std::fs::remove_file(rig.game.join("game.exe")).unwrap();
    let page = rig.page();
    refused(&page, "No Windows executable");
    assert_eq!(page["unsupported"], true);
}

/// What a shared log file would show. The log's path and the home folder are read from the environment, so the test
/// runs itself again in a process that has them set.
#[test]
fn the_plugin_log_names_no_account() {
    if std::env::var_os("DRL_PLUGIN_LOG").is_none() {
        let home = std::env::temp_dir().join(format!("reshade-log-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "service::tests::calls::the_plugin_log_names_no_account",
            ])
            .env("DRL_PLUGIN_LOG", home.join("plugin.log"))
            .env("DECKY_USER_HOME", &home)
            .env("TMPDIR", &home) // the fake Steam goes there
            .output()
            .unwrap();
        let log = std::fs::read_to_string(home.join("plugin.log")).unwrap_or_default();
        std::fs::remove_dir_all(&home).unwrap();
        assert!(run.status.success(), "{run:?}");
        assert!(log.contains("enable 10 done"), "{log}");
        assert!(!log.contains(&*home.to_string_lossy()), "{log}");
        return;
    }
    let rig = Rig::new("log");
    let home = dk::user_home().unwrap().to_string_lossy().into_owned();
    let prefix = rig.steam.root.join("steamapps/compatdata/10");
    rig.steam
        .file(&prefix.join("pfx/user.reg"), b"WINE REGISTRY Version 2\n");
    assert_eq!(rig.enable("game.exe", "opengl32", false, "")["ok"], true);
    // a folder that cannot be made: the path is in the line of the error
    let shaders = rig.reshade.shaders_root();
    let _ = std::fs::remove_dir_all(&shaders);
    rig.steam.file(&shaders, b"a file");
    rig.reshade.start();
    let answer = rig.call("get_logs", json!([10]));
    let log = answer["plugin"].as_str().unwrap();
    let shown = |path: &Path| path.to_string_lossy().replace(&home, "~");
    for path in [&prefix, &shaders] {
        assert!(log.contains(&shown(path)), "{log}");
    }
    assert!(!log.contains(&home), "{log}");
}
