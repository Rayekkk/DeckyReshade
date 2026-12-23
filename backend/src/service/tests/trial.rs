// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
//! Every call that changes something, on trial: it is refused, it panics (also halfway through its work on files) or
//! the disk is full. Nothing stays busy, the list in memory is the one on the disk, no file of the user's is lost, and
//! the same call made again leaves what it leaves when nothing went wrong.
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

use dk::fs::fault;

use crate::tests::SAVES;

use super::calls::Rig;
use super::*;
use crate::manifest::Manifest;
use games::tests::pe;

/// What goes wrong in a call.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Trouble {
    /// Every write fails.
    DiskFull,
    /// A panic on the thread that answers the panel, where the call needs what is held.
    PanicHere,
    /// A panic when the work on the games is done.
    PanicAfter,
    /// A panic at the n-th save of the list of games (from 0), with the work done until then on the disk.
    PanicAtSave(usize),
    /// The n-th step of a write (from 0) is its last, and a panic follows.
    PanicAtStep(usize),
}

thread_local! {
    static TROUBLE: Cell<Option<Trouble>> = const { Cell::new(None) };
}

/// Whether the trouble happened at all: a step or a save past the last one does not.
static HIT: std::sync::Mutex<Vec<std::thread::ThreadId>> = std::sync::Mutex::new(vec![]);

/// `Reshade::change` hands its work through here: the trouble of the test's thread happens on the thread that works.
pub fn on_trial<T>(
    work: impl FnOnce(&mut Manifest) -> Result<T, Error>,
) -> impl FnOnce(&mut Manifest) -> Result<T, Error> {
    let trouble = TROUBLE.get();
    let test = std::thread::current().id();
    let hit = move || HIT.lock().unwrap().push(test);
    move |manifest| {
        match trouble {
            Some(Trouble::DiskFull) => fault::fail_after_bytes(0, fault::ENOSPC),
            Some(Trouble::PanicAtSave(n)) => SAVES.set(Some(n)),
            Some(Trouble::PanicAtStep(n)) => fault::kill_at_step(n),
            _ => {}
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(manifest)));
        SAVES.set(None);
        let killed = matches!(trouble, Some(Trouble::PanicAtStep(n)) if fault::steps().len() > n);
        fault::clear();
        match result {
            Err(panic) => {
                hit();
                std::panic::resume_unwind(panic)
            }
            Ok(_) if killed || trouble == Some(Trouble::PanicAfter) => {
                hit();
                panic!("on trial")
            }
            Ok(result) => result,
        }
    }
}

type Setup = fn(&Rig);

/// What a call needs on the thread that answers the panel: borrowed by the test, it makes the call panic there.
#[derive(Clone, Copy, PartialEq)]
enum Held {
    Settings,
    Manifest,
    Games,
    Release,
    Packages,
    Renodx,
    Sessions,
}

struct Change {
    name: &'static str,
    args: Value,
    /// What the game is like before the call.
    before: Setup,
    held: Held,
    /// What makes it refuse, what takes that away again, and what the message says.
    refused: Option<(Setup, Setup, &'static str)>,
    /// What the message on a full disk says; None: the call answers as always, nothing the user asked for is lost.
    disk_full: Option<&'static str>,
    /// Without the network it is always refused.
    offline: bool,
}

const ANOTHER: &str = "crosire's ReShade version '5.9.2.1758'";
const ANOTHER_BACKUP: &str = "dxgi.dll.deckyreshade-backup";

fn on(rig: &Rig) {
    let answer = rig.call("enable_game", json!([10, "game.exe", "dxgi", false, ""]));
    assert_eq!(answer["ok"], true, "{answer}");
}

/// Another ReShade set aside, and the game's own old compiler.
fn on_over_another(rig: &Rig) {
    another(rig);
    let args = json!([10, "game.exe", "dxgi", false, "", true]);
    let answer = rig.call("enable_game", args);
    assert_eq!(answer["ok"], true, "{answer}");
}

fn another(rig: &Rig) {
    std::fs::write(rig.game.join("dxgi.dll"), ANOTHER).unwrap();
}

/// The Downloads folder with this mode.
fn downloads(rig: &Rig, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let folder = rig.steam.home.join("Downloads");
    let _ = std::fs::create_dir(&folder);
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn busy(rig: &Rig) {
    rig.reshade.job.borrow_mut().task = "Another".into();
}

fn free(rig: &Rig) {
    rig.reshade.job.borrow_mut().task.clear();
}

fn changes() -> Vec<Change> {
    let lock: Setup = |rig| rig.reshade.manifest.borrow_mut().problem = "damaged".into();
    let unlock: Setup = |rig| rig.reshade.manifest.borrow_mut().problem.clear();
    let damaged = Some((lock, unlock, "damaged"));
    let waits: Option<(Setup, Setup, &str)> = Some((busy, free, "Wait for “Another” to finish."));
    let change = |name, args| Change {
        name,
        args,
        before: on,
        held: Held::Manifest,
        refused: None,
        disk_full: None,
        offline: false,
    };
    let job = |name, args| Change {
        refused: waits,
        held: Held::Release,
        ..change(name, args)
    };
    let not_saved = Some("The settings could not be saved (");
    let not_written = Some("could not write to the game folder (");
    let enable = |api: &str, replace| json!([10, "game.exe", api, false, "", replace]);
    vec![
        Change {
            held: Held::Settings,
            disk_full: not_saved,
            ..change("set_setting", json!(["use_launch_options", true]))
        },
        Change {
            disk_full: not_saved,
            ..job("set_setting", json!(["addon", false]))
        },
        Change {
            disk_full: not_saved,
            ..job("set_version", json!(["6.4.1"]))
        },
        Change {
            // it only answers with a changed setting when nothing is installed
            before: |rig| {
                on(rig);
                rig.reshade.release.borrow_mut().version = None;
            },
            held: Held::Settings,
            disk_full: not_saved,
            ..change("set_version", json!(["6.4.1"]))
        },
        Change {
            held: Held::Games,
            ..change("scan_games", json!([]))
        },
        Change {
            // the game was uninstalled: it is taken from the list
            before: |rig| {
                on(rig);
                std::fs::remove_dir_all(&rig.game).unwrap();
            },
            held: Held::Games,
            ..change("scan_games", json!([]))
        },
        Change {
            held: Held::Renodx,
            ..change("refresh_renodx", json!([]))
        },
        Change {
            disk_full: not_saved,
            before: |rig| {
                on(rig);
                let package = rig.reshade.shaders_root().join("index.json");
                rig.steam.file(&package, br#"{"standard-effects": []}"#);
            },
            ..job("setup", json!([true, "6.4.1", false]))
        },
        Change {
            held: Held::Release,
            disk_full: Some(dk::rpc::UNEXPECTED),
            ..change("check_reshade", json!([]))
        },
        Change {
            disk_full: Some(dk::rpc::UNEXPECTED),
            ..job("update_reshade", json!([]))
        },
        Change {
            held: Held::Packages,
            offline: true,
            disk_full: Some("cancelled"), // without the network it does not come to a write
            ..job("load_packages", json!([]))
        },
        Change {
            before: |rig| *rig.reshade.packages.borrow_mut() = Some(vec![package()]),
            held: Held::Settings,
            offline: true,
            disk_full: Some(dk::rpc::UNEXPECTED),
            ..job("set_package", json!(["one", true]))
        },
        Change {
            before: |rig| *rig.reshade.packages.borrow_mut() = Some(vec![package()]),
            held: Held::Settings,
            ..job("set_package", json!(["one", false]))
        },
        Change {
            held: Held::Packages,
            offline: true,
            disk_full: Some("cancelled"), // without the network it does not come to a write
            ..job("update_shaders", json!([]))
        },
        Change {
            before: |_| {},
            held: Held::Manifest,
            disk_full: Some(dk::rpc::UNEXPECTED),
            ..job("remove_data", json!([]))
        },
        Change {
            before: another,
            refused: Some((lock, unlock, "damaged")),
            disk_full: not_written,
            ..change("enable_game", enable("dxgi", true))
        },
        Change {
            // another file has the name
            before: |_| {},
            refused: Some((
                |rig| std::fs::write(rig.game.join("d3d11.dll"), "a mod").unwrap(),
                |rig| std::fs::remove_file(rig.game.join("d3d11.dll")).unwrap(),
                "d3d11.dll already exists",
            )),
            disk_full: not_written,
            ..change("enable_game", enable("d3d11", false))
        },
        Change {
            // another API: off and on again, with the other ReShade still set aside
            before: on_over_another,
            refused: damaged,
            disk_full: not_written,
            ..change("enable_game", enable("d3d11", false))
        },
        Change {
            before: on_over_another,
            refused: damaged,
            disk_full: Some(dk::rpc::UNEXPECTED),
            ..change("disable_game", json!([10]))
        },
        Change {
            held: Held::Sessions,
            ..change("session_started", json!([10]))
        },
        Change {
            before: |rig| {
                on(rig);
                rig.call("session_started", json!([10]));
            },
            held: Held::Sessions,
            ..change("session_ended", json!([10]))
        },
        Change {
            held: Held::Games,
            refused: Some((
                |rig| downloads(rig, 0o555),
                |rig| downloads(rig, 0o755),
                "The report could not be saved (",
            )),
            ..change("save_report", json!([]))
        },
    ]
}

fn package() -> Package {
    Package {
        id: "one".into(),
        name: "One".into(),
        url: "https://github.com/crosire/reshade-shaders/archive/slim.zip".into(),
        ..Default::default()
    }
}

/// The library with the game before the call: other builds to switch to, and the game's own compiler, too old.
fn ready(change: &Change) -> Rig {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let rig = Rig::new(&format!("trial-{}", COUNT.fetch_add(1, Ordering::Relaxed)));
    for build in ["6.4.1-addon", "6.4.1", "6.5.1", "6.9.1-addon"] {
        for bits in [32, 64] {
            let dll = format!("{build}/ReShade{bits}.dll");
            rig.steam
                .file(&rig.reshade.reshade_root().join(dll), build.as_bytes());
        }
    }
    std::fs::write(rig.game.join(install::COMPILER), "the game's own").unwrap();
    std::fs::write(rig.game.join("two.exe"), pe(64, &["d3d11.dll"])).unwrap();
    (change.before)(&rig);
    rig
}

/// Makes the call with the trouble; whether it happened.
fn in_trouble(rig: &Rig, trouble: Trouble, change: &Change) -> (Value, bool) {
    let me = std::thread::current().id();
    HIT.lock().unwrap().retain(|test| *test != me);
    let r = &rig.reshade;
    let holds = |held| trouble == Trouble::PanicHere && change.held == held;
    let _settings = holds(Held::Settings).then(|| r.settings.borrow_mut());
    let _manifest = holds(Held::Manifest).then(|| r.manifest.borrow_mut());
    let _games = holds(Held::Games).then(|| r.games.borrow_mut());
    let _release = holds(Held::Release).then(|| r.release.borrow_mut());
    let _packages = holds(Held::Packages).then(|| r.packages.borrow_mut());
    let _renodx = holds(Held::Renodx).then(|| r.renodx.borrow_mut());
    let _sessions = holds(Held::Sessions).then(|| r.sessions.borrow_mut());
    if trouble == Trouble::DiskFull {
        fault::fail_after_bytes(0, fault::ENOSPC);
    }
    TROUBLE.set(Some(trouble));
    let answer = rig.call(change.name, change.args.clone());
    TROUBLE.set(None);
    fault::clear();
    let hit = HIT.lock().unwrap().contains(&me);
    (answer, hit)
}

/// The texts of the files under a folder, without the lines that hold a time.
fn texts(folder: &Path, at: &str, left: &mut Vec<String>) {
    let list = std::fs::read_dir(folder).into_iter().flatten();
    let mut files: Vec<_> = list.map(|f| f.unwrap()).collect();
    files.sort_by_key(|f| f.file_name());
    for file in files {
        let name = format!("{at}/{}", file.file_name().to_string_lossy());
        if name.contains("/.") || name.ends_with(".last-good") {
            continue; // of a write cut off: its temp file (swept at the next start) and a copy it did not come to
        }
        if file.path().is_dir() {
            texts(&file.path(), &name, left);
            continue;
        }
        let text = String::from_utf8_lossy(&std::fs::read(file.path()).unwrap()).into_owned();
        let timed = |line: &&str| line.contains("\"enabled_at\"") || line.contains("_at\":");
        let lines: Vec<&str> = text.lines().filter(|line| !timed(line)).collect();
        left.push(format!("{name}: {}", lines.join("\n")));
    }
}

/// What a call leaves: the panel's state, the plugin's files and the game's folder.
fn left(rig: &Rig) -> Vec<String> {
    let mut state = rig.call("get_state", json!([]))["state"].clone();
    state["home"] = Value::Null;
    state["job"]["error"] = Value::Null; // the last job's: the panel shows it until it is dismissed
    state["renodx"]["fetched_at"] = Value::Null;
    let mut left = vec![state.to_string()];
    for (folder, at) in [
        (&rig.reshade.paths.settings_dir, "settings"),
        (&rig.reshade.paths.data_dir, "data"),
        (&rig.game, "game"),
    ] {
        texts(folder, at, &mut left);
    }
    for own in [&rig.dir, &rig.steam.home] {
        let own = own.to_string_lossy();
        for text in &mut left {
            *text = text
                .replace(&*own, "@")
                .replace(&own.replace('/', "\\"), "@"); // the second in ReShade.ini
        }
    }
    left
}

/// Whether the list in memory is the one on the disk.
fn all_saved(rig: &Rig) -> bool {
    let list = Manifest::open(rig.reshade.paths.settings_dir.join("manifest.json"));
    rig.reshade.manifest.borrow().entries == list.entries
}

/// Whatever went wrong, nothing is busy and the settings are the ones on the disk.
fn check_after(rig: &Rig, at: &str) {
    assert_eq!(rig.reshade.job.borrow().task, "", "{at}: still busy");
    let settings = Settings::load(&rig.reshade.settings_path());
    assert_eq!(*rig.reshade.settings.borrow(), settings, "{at}");
    assert!(rig.reshade.lock.try_lock().is_ok(), "{at}: locked");
}

/// The other ReShade and the game's own compiler are in their places or beside them.
fn check_users_files(rig: &Rig, had_another: bool, at: &str) {
    if !rig.game.is_dir() {
        return;
    }
    let is = |name: &str, data: &str| {
        std::fs::read(rig.game.join(name)).is_ok_and(|d| d == data.as_bytes())
    };
    let own = "the game's own";
    let compiler = install::COMPILER;
    let aside = format!("{compiler}.deckyreshade-backup");
    assert!(is(compiler, own) || is(&aside, own), "{at}: compiler lost");
    let another = is("dxgi.dll", ANOTHER) || is(ANOTHER_BACKUP, ANOTHER);
    assert!(another || !had_another, "{at}: ReShade lost");
}

fn has_another(rig: &Rig) -> bool {
    let is = |name| std::fs::read(rig.game.join(name)).is_ok_and(|d| d == ANOTHER.as_bytes());
    is("dxgi.dll") || is(ANOTHER_BACKUP)
}

/// One trouble, then the same call again; false when the trouble never came.
fn on_the_stand(change: &Change, trouble: Trouble, untroubled: &[String]) -> bool {
    let at = format!("{} {} {trouble:?}", change.name, change.args);
    let rig = ready(change);
    let another = has_another(&rig);
    let (answer, hit) = in_trouble(&rig, trouble, change);
    let error = answer["error"].as_str().unwrap_or_default();
    match trouble {
        Trouble::DiskFull => match change.disk_full {
            Some(why) => {
                assert_eq!(answer["ok"], false, "{at}: {answer}");
                assert!(error.contains(why), "{at}: {answer}");
            }
            None => assert_eq!(answer["ok"], !change.offline, "{at}: {answer}"),
        },
        Trouble::PanicHere => {
            assert_eq!(answer["ok"], false, "{at}: {answer}");
            assert_eq!(error, dk::rpc::UNEXPECTED, "{at}");
        }
        // the list is checked beside what these were called for
        _ if ["scan_games", "session_ended"].contains(&change.name) => {
            assert_eq!(answer["ok"], true, "{at}: {answer}");
        }
        _ if hit => {
            assert_eq!(answer["ok"], false, "{at}: {answer}");
            assert_eq!(error, dk::rpc::UNEXPECTED, "{at}");
        }
        _ => return false,
    }
    check_after(&rig, &at);
    check_users_files(&rig, another, &at);
    // cut off in the middle, the work may have done more than the list on the disk says
    let newer = !all_saved(&rig);
    let whole = matches!(trouble, Trouble::PanicHere | Trouble::PanicAfter);
    assert!(
        !newer || !whole,
        "{at}: the list in memory is not the one on the disk"
    );
    if change.name == "session_ended" {
        return hit; // the session is over: there is no second end of it
    }
    let again = rig.call(change.name, change.args.clone());
    assert_eq!(again["ok"], !change.offline, "{at}, again: {again}");
    check_after(&rig, &at);
    if !all_saved(&rig) {
        assert!(newer, "{at}, again: not saved");
        rig.reshade.manifest.borrow_mut().save().unwrap(); // as the next change of any game does
    }
    // on a full disk the game is off with the other ReShade back, which another API leaves where it is
    if !(trouble == Trouble::DiskFull && another && change.args[2] == "d3d11") {
        assert_same(&left(&rig), untroubled, &format!("{at}, again"));
    }
    if rig.game.is_dir() {
        assert_eq!(rig.call("disable_game", json!([10]))["ok"], true, "{at}");
        let there = |name: &str| std::fs::read_to_string(rig.game.join(name)).ok();
        let own = there(install::COMPILER);
        assert_eq!(own.as_deref(), Some("the game's own"), "{at}, off");
        let dll = there("dxgi.dll");
        assert_eq!(dll.as_deref(), another.then_some(ANOTHER), "{at}, off");
    }
    hit
}

fn assert_same(left: &[String], untroubled: &[String], at: &str) {
    let other = |of: &[String], than: &[String]| -> Vec<String> {
        of.iter().filter(|x| !than.contains(x)).cloned().collect()
    };
    let (now, usual) = (other(left, untroubled), other(untroubled, left));
    assert!(
        now.is_empty() && usual.is_empty(),
        "{at}: {now:#?}\nnot {usual:#?}"
    );
}

#[test]
fn a_call_that_failed_says_why_and_works_when_made_again() {
    for change in changes() {
        let rig = ready(&change);
        let answer = rig.call(change.name, change.args.clone());
        let name = format!("{} {}", change.name, change.args);
        assert_eq!(answer["ok"], !change.offline, "{name}: {answer}");
        check_after(&rig, &name);
        assert!(all_saved(&rig), "{name}: not saved");
        let untroubled = left(&rig);
        if let Some((set, unset, why)) = change.refused {
            let rig = ready(&change);
            set(&rig);
            let answer = rig.call(change.name, change.args.clone());
            assert_eq!(answer["ok"], false, "{name}: {answer}");
            let error = answer["error"].as_str().unwrap();
            assert!(error.contains(why), "{name}: {error}");
            unset(&rig);
            check_after(&rig, &name);
            assert!(all_saved(&rig), "{name}, refused: not saved");
            rig.call(change.name, change.args.clone());
            assert_same(&left(&rig), &untroubled, &format!("{name}, refused before"));
        }
        for trouble in [Trouble::DiskFull, Trouble::PanicHere] {
            on_the_stand(&change, trouble, &untroubled);
        }
    }
}

/// Every call that works on the games' files, panicking at every save of the list and every step of every write.
#[test]
fn a_panic_anywhere_in_the_work_on_files_leaves_a_state_to_go_on_from() {
    let mut hits = 0;
    for change in changes() {
        let on_files = [
            "set_setting",
            "set_version",
            "setup",
            "enable_game",
            "disable_game",
        ];
        let scans = change.name == "scan_games";
        if !(on_files.contains(&change.name) || scans) || change.held == Held::Settings {
            continue;
        }
        let rig = ready(&change);
        rig.call(change.name, change.args.clone());
        let untroubled = left(&rig);
        on_the_stand(&change, Trouble::PanicAfter, &untroubled);
        for kind in [Trouble::PanicAtSave, Trouble::PanicAtStep] {
            let mut n = 0;
            while on_the_stand(&change, kind(n), &untroubled) {
                (n, hits) = (n + 1, hits + 1);
            }
        }
    }
    assert!(hits > 100, "{hits}");
}

/// A game was turned off on a full disk, so the list there still has it: a panic in a later change does not bring it
/// back.
#[test]
fn a_panic_does_not_bring_back_a_list_older_than_the_one_in_memory() {
    let changes = changes();
    let off = changes.iter().find(|c| c.name == "disable_game").unwrap();
    let rig = ready(off);
    let (answer, _) = in_trouble(&rig, Trouble::DiskFull, off);
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(!all_saved(&rig));
    let (answer, hit) = in_trouble(&rig, Trouble::PanicAfter, off);
    assert!(hit && answer["error"] == dk::rpc::UNEXPECTED, "{answer}");
    assert!(rig.reshade.manifest.borrow().entries.is_empty());
}

/// Turning a game on was cut off, and the start that finishes it panics halfway: the calls get their answers, and the
/// next start ends the work.
#[test]
fn a_panic_while_the_plugin_starts_does_not_leave_the_panel_waiting() {
    let change = &changes()[0];
    let rig = ready(change);
    let settings = json!({"addon": false, "version": "6.4.1", "use_launch_options": true});
    rig.steam.file(
        &rig.reshade.settings_path(),
        settings.to_string().as_bytes(),
    );
    let cut = |rig: &Rig| {
        let mut list = rig.reshade.manifest.borrow_mut();
        list.entries[&10].enabled_at = None;
        list.save().unwrap();
    };
    cut(&rig);
    let start = || {
        rig.run(async {
            rig.reshade.start_safely().await;
            Ok(Value::Null)
        })
    };
    SAVES.set(Some(2)); // the last one
    start();
    SAVES.set(None);
    check_after(&rig, "start");
    let state = rig.call("get_state", json!([]))["state"].clone();
    assert_eq!(state["enabled"], json!([]), "its files are gone");
    assert_eq!(state["settings"], settings);
    let list = Manifest::open(rig.reshade.paths.settings_dir.join("manifest.json"));
    assert!(list.entries.contains_key(&10), "the disk does not know yet");
    *rig.reshade.manifest.borrow_mut() = list;
    start();
    check_after(&rig, "next start");
    assert!(rig.reshade.manifest.borrow().entries.is_empty());
    check_users_files(&rig, false, "next start");
}
