// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;
use serde_json::json;

#[test]
fn names_reduce_as_in_python() {
    // values from 1.1.0's key and base_key
    for (name, k, base) in [
        (
            "Café Owner Simulator™",
            "cafeownersimulator",
            "cafeownersimulator",
        ),
        ("Hades II (Unity Engine)", "hadesiiunityengine", "hadesii"),
        ("ÆON: The Game [Beta]", "onthegamebeta", "onthegamebeta"),
        ("", "", ""),
    ] {
        assert_eq!(
            (key(name), base_key(name)),
            (k.to_owned(), base.to_owned()),
            "{name}"
        );
    }
}

#[test]
fn only_vouched_sources_are_trusted() {
    let github = "https://github.com/mqhaji/renodx/releases/download/snapshot/renodx-x.addon64";
    let pages = "https://clshortfuse.github.io/renodx/renodx-y.addon64";
    assert!(trusted(&json!(github)) && trusted(&json!(pages)));
    assert_eq!(host(Some(&json!(pages))), "github.com/clshortfuse");
    assert_eq!(
        source(pages),
        Some((
            "clshortfuse".into(),
            "renodx".into(),
            "snapshot".into(),
            "renodx-y.addon64".into()
        ))
    );
    assert!(!trusted(&json!("https://evil.example/x")) && !trusted(&json!(5)));
    assert_eq!(host(Some(&json!("https://evil.example/x"))), "");
}
