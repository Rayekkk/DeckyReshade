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
