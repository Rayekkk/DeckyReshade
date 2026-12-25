// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! DeckyReshade - ReShade for Steam and non-Steam games under Proton, set up from Gaming Mode.
//!
//! ReShade (release.rs) and shader packages (shaders.rs) are downloaded once into the plugin's data folder; each game
//! gets the ReShade DLL for its executable and API plus a ReShade.ini pointing at the shared shaders (install.rs).
//! Launch options are not needed: Proton loads ReShade from the game folder by itself, and the APIs it does not cover
//! get a Wine setting in the game's prefix. Long downloads run one at a time as a "job" the panel polls.
//!
//! Every RPC answers {"ok", "error"?, "state"?, ...} (DeckyKit D2, dk::rpc). A failed job also stays in
//! state.job.error, which the panel shows until the user dismisses it. The files are those of DeckyReshade 1.x, so the
//! games set up and the settings carry over.

// dk::plugin's log macros, but the home folder is logged as ~ (diag::log); use no others
macro_rules! info { ($($t:tt)*) => { $crate::diag::log(dk::plugin::Level::Info, &format!($($t)*)) } }
macro_rules! warn { ($($t:tt)*) => { $crate::diag::log(dk::plugin::Level::Warning, &format!($($t)*)) } }
macro_rules! error { ($($t:tt)*) => { $crate::diag::log(dk::plugin::Level::Error, &format!($($t)*)) } }

mod diag;
mod games;
mod install;
mod manifest;
mod paths;
mod release;
mod renodx;
mod saved;
mod service;
mod shaders;

use std::rc::Rc;

use dk::json;
use dk::plugin::Plugin;
use dk::rpc::{Boundary, Ready, TypedMethods, on};

use service::{Paths, Reshade};

fn plugin(reshade: Rc<Reshade>, ready: Ready) -> Plugin {
    let rpc = Boundary::new(Some(ready.clone())).log_to(diag::log);
    let r = &reshade;
    let (boot, end, left) = (reshade.clone(), reshade.clone(), reshade.clone());
    Plugin::new()
        .rpc(&rpc, "get_state", &[], &[], on(r, Reshade::get_state))
        .rpc(
            &rpc,
            "set_setting",
            &["key", "value"],
            &[],
            on(r, Reshade::set_setting),
        )
        .rpc(
            &rpc,
            "set_version",
            &["version"],
            &[],
            on(r, Reshade::set_version),
        )
        .rpc(&rpc, "scan_games", &[], &[], on(r, Reshade::scan_games))
        .rpc(
            &rpc,
            "refresh_renodx",
            &[],
            &[],
            on(r, Reshade::refresh_renodx),
        )
        .rpc(
            &rpc,
            "get_renodx_mods",
            &[],
            &[],
            on(r, Reshade::get_renodx_mods),
        )
        .rpc(
            &rpc,
            "setup",
            &["addon", "version", "autohdr"],
            &[],
            on(r, Reshade::setup),
        )
        .rpc(
            &rpc,
            "check_reshade",
            &[],
            &[],
            on(r, Reshade::check_reshade),
        )
        .rpc(
            &rpc,
            "update_reshade",
            &[],
            &[("quiet", json!(false))],
            on(r, Reshade::update_reshade),
        )
        .rpc(
            &rpc,
            "load_packages",
            &[],
            &[],
            on(r, Reshade::load_packages),
        )
        .rpc(
            &rpc,
            "set_package",
            &["pid", "on"],
            &[],
            on(r, Reshade::set_package),
        )
        .rpc(
            &rpc,
            "update_shaders",
            &[],
            &[],
            on(r, Reshade::update_shaders),
        )
        .rpc(&rpc, "remove_data", &[], &[], on(r, Reshade::remove_data))
        .rpc(
            &rpc,
            "get_game",
            &["appid"],
            &[("exe", json!("")), ("renodx", json!(""))],
            on(r, Reshade::get_game),
        )
        .rpc(
            &rpc,
            "enable_game",
            &["appid", "exe", "api", "autohdr", "renodx"],
            &[("replace", json!(false))],
            on(r, Reshade::enable_game),
        )
        .rpc(
            &rpc,
            "disable_game",
            &["appid"],
            &[],
            on(r, Reshade::disable_game),
        )
        .rpc(
            &rpc,
            "session_started",
            &["appid"],
            &[],
            on(r, Reshade::session_started),
        )
        .rpc(
            &rpc,
            "session_ended",
            &["appid"],
            &[],
            on(r, Reshade::session_ended),
        )
        .rpc(
            &rpc,
            "get_logs",
            &[],
            &[("appid", json!(0)), ("exe", json!(""))],
            on(r, Reshade::get_logs),
        )
        .rpc(&rpc, "save_report", &[], &[], on(r, Reshade::save_report))
        .rpc(
            &rpc,
            "check_for_updates",
            &[],
            &[("channel", json!("stable"))],
            on(r, Reshade::check_for_updates),
        )
        .rpc(
            &rpc,
            "perform_update",
            &["expected_version"],
            &[("channel", json!("stable"))],
            on(r, Reshade::perform_update),
        )
        .on_main(move || async move {
            boot.start_safely().await;
            ready.set();
            boot.start_tasks();
        })
        .on_unload(move || async move { end.unload() })
        // Decky runs this on every plugin *update* too (an update is uninstall + install), so tearing games down here
        // would switch ReShade off everywhere on each update. "Turn off ReShade in all games" in the panel is the
        // cleanup before a real uninstall.
        .on_uninstall(move || async move {
            info!(
                "uninstall/update: leaving {} game(s) set up",
                left.manifest.borrow().entries.len()
            );
        })
}

fn main() {
    dk::plugin::relay_if_asked(); // first: under Decky Loader main runs twice
    // without these folders every path would be relative to wherever the process was started
    let folders = (
        dk::user_home(),
        dk::plugin::plugin_dir(),
        dk::plugin::settings_dir(),
        dk::plugin::runtime_dir(),
    );
    let (Ok(home), Some(plugin_dir), Some(settings_dir), Some(data_dir)) = folders else {
        eprintln!(
            "DeckyReshade cannot start: Decky did not say where the home, plugin, settings and data folders are"
        );
        std::process::exit(1);
    };
    let paths = Paths {
        home,
        plugin_dir,
        settings_dir,
        data_dir,
    };
    plugin(Rc::new(Reshade::new(paths)), Ready::new()).run()
}

#[cfg(test)]
mod tests;
