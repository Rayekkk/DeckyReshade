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
//! state.job.error, which the panel shows until the user dismisses it. Every answer and file is the one
//! DeckyReshade 1.x (Python) gave, so the games set up and the settings carry over.

// dk::plugin's log macros, but the home folder is logged as ~ (diag::log); use no others
macro_rules! info { ($($t:tt)*) => { $crate::diag::log(dk::plugin::Level::Info, &format!($($t)*)) } }
macro_rules! warn { ($($t:tt)*) => { $crate::diag::log(dk::plugin::Level::Warning, &format!($($t)*)) } }
macro_rules! error { ($($t:tt)*) => { $crate::diag::log(dk::plugin::Level::Error, &format!($($t)*)) } }

mod diag;
mod games;
mod install;
mod release;
mod renodx;
mod service;
mod shaders;
mod values;

use std::rc::Rc;

use dk::json;
use dk::plugin::Plugin;
use dk::rpc::{Boundary, Methods, Ready, ok};

use service::{Paths, Reshade, Work};

fn plugin(reshade: Rc<Reshade>, ready: Ready) -> Plugin {
    let rpc = Boundary::new(Some(ready.clone())).log_to(diag::log);
    let r = || reshade.clone();
    Plugin::new()
        .rpc(&rpc, "get_state", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { Ok(ok(Some(s.state()?))) }
            }
        })
        .rpc(&rpc, "set_setting", &["key", "value"], &[], {
            let s = r();
            move |[k, v]| {
                let s = s.clone();
                async move { s.set_setting(&k, &v).await }
            }
        })
        .rpc(&rpc, "set_version", &["version"], &[], {
            let s = r();
            move |[v]| {
                let s = s.clone();
                async move { s.set_version(&v).await }
            }
        })
        .rpc(&rpc, "scan_games", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { s.scan_games().await }
            }
        })
        .rpc(&rpc, "refresh_renodx", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { s.refresh_renodx().await }
            }
        })
        .rpc(&rpc, "get_renodx_mods", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { Ok(s.get_renodx_mods()) }
            }
        })
        .rpc(&rpc, "setup", &["addon", "version", "autohdr"], &[], {
            let s = r();
            move |[a, v, h]| {
                let s = s.clone();
                async move { s.setup(&a, &v, &h).await }
            }
        })
        .rpc(&rpc, "check_reshade", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { s.check().await.and_then(|_| Ok(ok(Some(s.state()?)))) }
            }
        })
        .rpc(&rpc, "update_reshade", &[], &[("quiet", json!(false))], {
            let s = r();
            move |[q]| {
                let s = s.clone();
                async move {
                    s.job(
                        "Checking for a new ReShade…",
                        values::truthy(&q),
                        Work::Update,
                    )
                    .await
                }
            }
        })
        .rpc(&rpc, "load_packages", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move {
                    s.job(
                        "Loading the shader package list…",
                        false,
                        Work::LoadPackages,
                    )
                    .await
                }
            }
        })
        .rpc(&rpc, "set_package", &["pid", "on"], &[], {
            let s = r();
            move |[p, o]| {
                let s = s.clone();
                async move { s.set_package(&p, &o).await }
            }
        })
        .rpc(&rpc, "update_shaders", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { s.job("Updating shaders…", false, Work::UpdateShaders).await }
            }
        })
        .rpc(&rpc, "remove_data", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move {
                    s.job("Removing downloaded files…", false, Work::RemoveData)
                        .await
                }
            }
        })
        .rpc(
            &rpc,
            "get_game",
            &["appid"],
            &[("exe", json!("")), ("renodx", json!(""))],
            {
                let s = r();
                move |[a, e, r]| {
                    let s = s.clone();
                    async move { s.get_game(&a, &e, &r).await }
                }
            },
        )
        .rpc(
            &rpc,
            "enable_game",
            &["appid", "exe", "api", "autohdr", "renodx"],
            &[("replace", json!(false))],
            {
                let s = r();
                move |[a, e, p, h, r, replace]| {
                    let s = s.clone();
                    async move {
                        s.enable_game(&a, &e, &p, &h, &r, replace == json!(true))
                            .await
                    }
                }
            },
        )
        .rpc(&rpc, "disable_game", &["appid"], &[], {
            let s = r();
            move |[a]| {
                let s = s.clone();
                async move { s.disable_game(&a).await }
            }
        })
        .rpc(&rpc, "session_started", &["appid"], &[], {
            let s = r();
            move |[a]| {
                let s = s.clone();
                async move { s.session_started(&a) }
            }
        })
        .rpc(&rpc, "session_ended", &["appid"], &[], {
            let s = r();
            move |[a]| {
                let s = s.clone();
                async move { s.session_ended(&a).await }
            }
        })
        .rpc(
            &rpc,
            "get_logs",
            &[],
            &[("appid", json!(0)), ("exe", json!(""))],
            {
                let s = r();
                move |[a, e]| {
                    let s = s.clone();
                    async move { s.get_logs(&a, &e).await }
                }
            },
        )
        .rpc(&rpc, "save_report", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { s.save_report().await }
            }
        })
        .rpc(&rpc, "check_for_updates", &[], &[], {
            let s = r();
            move |[]| {
                let s = s.clone();
                async move { Ok(s.updates.check(true).await) }
            }
        })
        .rpc(&rpc, "perform_update", &["expected_version"], &[], {
            let s = r();
            move |[v]| {
                let s = s.clone();
                async move { Ok(s.updates.download(&values::str_of(&v)).await) }
            }
        })
        .on_main({
            let main = r();
            move || async move {
                let started = main.start();
                ready.set(); // also after a failure: calls then answer instead of hanging
                if let Err(e) = started {
                    error!("start: {e}");
                    return;
                }
                main.start_tasks();
            }
        })
        .on_unload({
            let unload = r();
            move || async move { unload.unload() }
        })
        // Decky runs this on every plugin *update* too (an update is uninstall + install), so tearing games down here
        // would switch ReShade off everywhere on each update. "Turn off ReShade in all games" in the panel is the
        // cleanup before a real uninstall.
        .on_uninstall({
            let uninstall = r();
            move || async move {
                info!(
                    "uninstall/update: leaving {} game(s) set up",
                    uninstall.manifest.borrow().entries.len()
                );
            }
        })
}

fn main() {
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
