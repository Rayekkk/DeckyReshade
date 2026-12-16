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

#[test]
fn unpack_deduplicates_destinations_and_enforces_limits() {
    use std::io::Write as _;
    let dir = std::env::temp_dir().join(format!("reshade-unpack-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pkg = json!({"shaders": "Std", "textures": "", "deny": []});

    let write_zip = |name: &str, entries: &[(&str, &[u8])]| {
        let path = dir.join(name);
        let mut w = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (entry, data) in entries {
            w.start_file(*entry, opts).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
        path
    };

    // Distinct archive entries mapping to the same destination must only be returned once.
    let dup = write_zip(
        "dup.zip",
        &[
            ("repo-main/Shaders/A.fx", b"first"),
            ("other-root/Shaders/A.fx", b"second"),
        ],
    );
    let out_dir = dir.join("out");
    let got = unpack_within(&dup, &out_dir, &pkg, "Std", 1024).unwrap();
    assert_eq!(got, vec!["Shaders/Std/A.fx"]);
    assert_eq!(
        std::fs::read(out_dir.join("Shaders/Std/A.fx")).unwrap(),
        b"second"
    );

    // Real decompressed bytes exceeding the limit must fail even if compressed size is tiny.
    let big = write_zip("big.zip", &[("repo-main/Shaders/Big.fx", &[b'x'; 256])]);
    let err = unpack_within(&big, &dir.join("out2"), &pkg, "Std", 64).unwrap_err();
    assert!(err.message().contains("size limit"), "{err}");

    // Exceeding MAX_MEMBERS must fail upfront.
    let many_path = dir.join("many.zip");
    {
        let mut w = zip::ZipWriter::new(std::fs::File::create(&many_path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        for i in 0..=MAX_MEMBERS {
            w.start_file(format!("repo-main/Shaders/f{i}.fx"), opts)
                .unwrap();
        }
        w.finish().unwrap();
    }
    let err = unpack_within(&many_path, &dir.join("out3"), &pkg, "Std", 1024).unwrap_err();
    assert!(err.message().contains("too many archive entries"), "{err}");

    let _ = std::fs::remove_dir_all(&dir);
}
