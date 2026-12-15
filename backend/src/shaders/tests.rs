// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;
use serde_json::json;

#[test]
fn package_ids_as_in_python() {
    assert_eq!(package_id("SweetFX by CeeJay.dk"), "sweetfx-by-ceejay-dk");
    assert_eq!(package_id("qUINT by Marty McFly"), "quint-by-marty-mcfly");
}

#[test]
fn the_list_reads_as_in_python() {
    // 1.1.0's parse_list of the same text; a package from anywhere but GitHub is left out
    let text = "[00]\nEnabled=1\nRequired=1\nPackageName=Std\nPackageDescription=d\n  more\n\
                InstallPath=.\\reshade-shaders\\Shaders\\Std\nTextureInstallPath=.\\reshade-shaders\\Textures\n\
                DownloadUrl=https://github.com/a/b/archive/main.zip\nEffectFiles=A.fx,B.fx\nDenyEffectFiles=B.fx\n\
                [01]\nPackageName=Bad\nDownloadUrl=http://evil/x.zip\n";
    assert_eq!(
        json!(parse_list(text).unwrap()),
        json!([{"id": "std", "name": "Std", "description": "d\nmore",
                "url": "https://github.com/a/b/archive/main.zip", "default": true, "required": true,
                "shaders": "Std", "textures": "", "deny": ["b.fx"]}])
    );
}
