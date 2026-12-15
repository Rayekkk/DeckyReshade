// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;

#[test]
fn settings_keep_only_known_values() {
    let dir = std::env::temp_dir().join(format!("reshade-main-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    std::fs::write(
        &path,
        r#"{"addon": "yes", "version": "9.9.9", "use_launch_options": true, "x": 1}"#,
    )
    .unwrap();
    assert_eq!(
        Value::Object(load_settings(&path)),
        json!({"addon": true, "version": "latest", "use_launch_options": true})
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_missed_count_adds_as_in_python() {
    assert_eq!(plus_one(None).unwrap(), json!(1));
    assert_eq!(plus_one(Some(&json!(true))).unwrap(), json!(2));
    assert_eq!(plus_one(Some(&json!(1.5))).unwrap(), json!(2.5));
    assert_eq!(plus_one(Some(&json!("1"))).unwrap_err().name(), "TypeError");
}
