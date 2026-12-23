// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
//! What changes while a RenoDX mod is downloaded.
use std::time::Duration;

use super::*;
use crate::service::tests::calls::Rig;
use crate::tests::Running;

fn take_addon_build(rig: &Rig) {
    let root = rig.reshade.reshade_root();
    std::fs::rename(root.join("6.5.1-addon"), root.join("6.5.1")).unwrap();
    rig.reshade.release.borrow_mut().addon = Some(false);
}

fn wanted(rig: &Rig, choices: Choices, renodx: Option<Mod>) -> Wanted {
    Wanted {
        game: rig.reshade.game(10).unwrap(),
        install_dir: paths::text(&rig.game),
        exe: "game.exe".into(),
        api: "dxgi".into(),
        bits: 64,
        choices,
        renodx,
    }
}

/// Only the add-ons of the last choices are in the game, also when just a mod's file has a new name.
#[test]
fn other_add_ons_take_the_place_of_the_old_ones() {
    let rig = Rig::new("add-ons");
    for name in ["a.addon64", "a-2.addon64"] {
        let file = rig.reshade.renodx_root().join(name);
        rig.steam.file(&file, name.as_bytes());
    }
    let alpha = |file: &str| Choices {
        renodx: "Alpha".into(),
        renodx_file: Some(file.into()),
        ..Default::default()
    };
    let autohdr = Choices {
        autohdr: true,
        ..Default::default()
    };
    for (choices, there) in [
        (autohdr.clone(), Some("AutoHDR.addon64")),
        (Choices::default(), None),
        (alpha("a.addon64"), Some("a.addon64")),
        (alpha("a-2.addon64"), Some("a-2.addon64")),
        (autohdr, Some("AutoHDR.addon64")),
        (alpha("a.addon64"), Some("a.addon64")),
        (Choices::default(), None),
    ] {
        let wanted = wanted(&rig, choices.clone(), None);
        rig.run(async {
            let set_up = rig.reshade.set_up(wanted, String::new(), None, false);
            set_up.await.map(|()| Value::Null)
        });
        let names = std::fs::read_dir(&rig.game).unwrap();
        let names = names.map(|e| e.unwrap().file_name().into_string().unwrap());
        let add_ons: Vec<String> = names.filter(|n| n.contains(".addon")).collect();
        assert_eq!(add_ons, Vec::from_iter(there), "{choices:?}");
        assert!(rig.game.join("dxgi.dll").exists(), "{choices:?}");
    }
}

#[test]
fn what_changed_during_a_download_stops_the_turn_on() {
    let rig = Rig::new("check-again");
    let wanted = |autohdr, renodx: Option<Mod>| {
        let choices = Choices {
            autohdr,
            ..Default::default()
        };
        wanted(&rig, choices, renodx)
    };
    let with_mod = || wanted(false, Some(Mod::default()));
    let prefix = rig.steam.root.join("steamapps/compatdata/10");
    let ini = GameIni {
        prefix: paths::text(&prefix),
        change: EngineIni {
            path: String::new(),
            values: IniValues::new(),
        },
    };
    let check = |wanted: &Wanted| rig.reshade.check_again(wanted, Some(&ini));
    let refused = |wanted: &Wanted, why: &str| {
        let e = check(wanted).unwrap_err();
        assert!(e.is_refusal() && e.message().contains(why), "{e}");
    };
    check(&with_mod()).unwrap();
    // the game was started
    let game = Running::new("sh", ("STEAM_COMPAT_DATA_PATH", prefix.to_str().unwrap()));
    refused(&with_mod(), "Close the game first");
    drop(game);
    check(&with_mod()).unwrap();
    // another build took the place of the one with add-ons
    take_addon_build(&rig);
    refused(&with_mod(), "need the add-on build");
    refused(&wanted(true, None), "need the add-on build");
    check(&wanted(false, None)).unwrap();
    std::fs::remove_dir_all(rig.reshade.reshade_root().join("6.5.1")).unwrap();
    refused(&wanted(false, None), "Set up ReShade first");
}

/// Another change holds the lock while the add-on build goes: asked again once it is free.
#[test]
fn a_turn_on_that_waited_is_checked_again() {
    // too short a wait and the first check refuses, in other words
    for wait in [100, 1_000, 10_000] {
        let rig = Rig::new("waited");
        let reshade = rig.reshade.clone();
        let args = (
            10,
            "game.exe".into(),
            "dxgi".into(),
            true,
            String::new(),
            false,
        );
        let answer = rig.run(async {
            let busy = reshade.lock.lock().await;
            let call = tokio::task::spawn_local(reshade.clone().enable_game(args));
            tokio::time::sleep(Duration::from_millis(wait)).await;
            take_addon_build(&rig);
            drop(busy);
            let answer = call.await.unwrap();
            Ok(json!(answer.map_err(|e| e.message().to_owned())))
        });
        if answer["Err"] == "AutoHDR needs the add-on build and a DirectX 10/11/12 game." {
            continue;
        }
        let why = "AutoHDR and RenoDX need the add-on build (ReShade version page).";
        assert_eq!(answer["Err"], why, "{answer}");
        assert!(!rig.game.join("dxgi.dll").exists());
        return;
    }
    panic!("the call never came to the lock");
}
