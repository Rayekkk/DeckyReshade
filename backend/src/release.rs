// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! ReShade itself, fetched from reshade.me on the device, and the shader compiler it needs under Proton
//! (reshade_release.py).
//!
//! ReShade is not published on GitHub; its homepage links the current installer as
//! `/downloads/ReShade_Setup_<version>[_Addon].exe`, and that link is the version check. The installer is a Windows
//! program with a ZIP archive appended, which holds ReShade32.dll and ReShade64.dll. Each DLL is accepted only when
//! its PE header says it is the 32- or 64-bit build its name claims.
//!
//! KNOWN lists the releases this plugin installs (one per minor version), each with the SHA-256 of both installers,
//! checked on download. reshade.me publishes no checksums, so only these versions are ever installed: "latest" means
//! the newest of them (`fallback`). The homepage still tells when ReShade has a newer release, which the panel shows.
//! Proton's own d3dcompiler_47 cannot compile ReShade's effects, so Microsoft's is used, from Mozilla's fxc2
//! repository at a fixed commit, checked against its SHA-256. The AutoHDR add-on (EndlesslyFlowering, MIT) comes from
//! its GitHub release, also pinned by SHA-256.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use dk::Error;
use dk::net::{Cancel, NetError, Options};
use regex::Regex;
use serde_json::Value;

use crate::games::machine_bits;
use crate::values;

const HOME_URL: &str = "https://reshade.me/";
/// version -> SHA-256 of `ReShade_Setup_<version>.exe` and of `ReShade_Setup_<version>_Addon.exe`
pub const KNOWN: [(&str, &str, &str); 7] = [
    (
        "6.9.0",
        "da0cd5c7b1e310e657458d69a88593249f5b484c3df925d81ed862a5e1bf175a",
        "838cff900d7a3f43825ec53bdeb48cf16db0583096005b05d144f0336312bddc",
    ),
    (
        "6.8.0",
        "207aea16205fbf952bc8fe1879966672454cf04002e7ad34237c7990a5b3c0b4",
        "afe4c8f13048306307983b8b3d41d5bf00a86820440b0e57dea10950e1176445",
    ),
    (
        "6.7.3",
        "56791fd065358e899c581ebefe2ad871399b7c7ae83fb85e1154c08a75a44147",
        "c78db69bd127e98054bd496fb422655f4a1cc664e28f8d12ce9835b2647bc571",
    ),
    (
        "6.6.2",
        "807e145eab98903b20f1fc743598a74e3a3be7394ab015b7f64231228168f04e",
        "208d710e21e15cd871fe37256bf97aad587620b4602c389453b7e099b7ba3217",
    ),
    (
        "6.5.1",
        "c384e89427865e119db4daf18c2c225b951a4cd07dbff92b65caf68c2a95ace0",
        "3be164186103dcf126af3d75d8efdf850c4ed9f88919505c16a52e6d0ef135a7",
    ),
    (
        "6.4.1",
        "0b974b8263b4a96276b83e86736729197eaa967ca7b3014b6dbc342f25be21ef",
        "130800ad62ee9743f85f24542a7b97fd29b2c18d427f5ad3540cddfeb6ce6e62",
    ),
    (
        "6.3.3",
        "4ddbdc032a914b567dd8f8caa59a5b785c32b490c0ba3c5040f544824c980a6c",
        "7999737f7bd01f0f380311ca4f48c5a3ddce046043b23481f9e0027c9f562b37",
    ),
];
const FXC2: &str =
    "https://raw.githubusercontent.com/mozilla/fxc2/9aba9b11079303d5577e0e3eb455f4d00f3b5946/dll/";
const AUTOHDR_RELEASE: &str =
    "https://github.com/EndlesslyFlowering/AutoHDR-ReShade/releases/download/2025.06.04/";

/// A file pinned by size and SHA-256, for one bitness.
struct Pinned {
    bits: u32,
    name: &'static str,
    size: usize,
    sha256: &'static str,
}

/// Tests have no network: the file they put there is the pinned one.
#[cfg(test)]
const COMPILERS: [Pinned; 2] = [
    Pinned {
        bits: 64,
        name: "d3dcompiler_47.dll",
        size: 3,
        sha256: "51a1f05af85e342e3c849b47d387086476282d5f50dc240c19216d6edfb1eb5a",
    },
    Pinned {
        bits: 32,
        name: "d3dcompiler_47_32.dll",
        size: 3,
        sha256: "51a1f05af85e342e3c849b47d387086476282d5f50dc240c19216d6edfb1eb5a",
    },
];

#[cfg(not(test))]
const COMPILERS: [Pinned; 2] = [
    Pinned {
        bits: 64,
        name: "d3dcompiler_47.dll",
        size: 4346120,
        sha256: "4432bbd1a390874f3f0a503d45cc48d346abc3a8c0213c289f4b615bf0ee84f3",
    },
    Pinned {
        bits: 32,
        name: "d3dcompiler_47_32.dll",
        size: 3657992,
        sha256: "2ad0d4987fc4624566b190e747c9d95038443956ed816abfd1e2d389b5ec0851",
    },
];
const AUTOHDR: [Pinned; 2] = [
    Pinned {
        bits: 64,
        name: "AutoHDR.addon64",
        size: 51200,
        sha256: "e4fc8cb75e6ff5315179eff0cfdbd3386f333a2d2d4911ee199094c887ae8a10",
    },
    Pinned {
        bits: 32,
        name: "AutoHDR.addon32",
        size: 44544,
        sha256: "189f09998d7767cf164443f4e5e7bd3af3c16c412ffbfa90bc9e94dd4d559e54",
    },
];
/// In Python's dict order: 64 first.
const DLLS: [(u32, &str); 2] = [(64, "ReShade64.dll"), (32, "ReShade32.dll")];
const MAX_PAGE: usize = 2 << 20;
const MAX_SETUP: usize = 64 << 20;
const MAX_DLL: u64 = 32 << 20;
const RESHADE_HOSTS: &[&str] = &["reshade.me"];
const COMPILER_HOSTS: &[&str] = &["raw.githubusercontent.com"];

static LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"/downloads/ReShade_Setup_(\d{1,3}\.\d{1,3}\.\d{1,3})(?:_Addon)?\.exe").unwrap()
});
static BUILD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d+\.\d+\.\d+(-addon)?(\.part)?$").unwrap());

pub fn error(message: impl Into<String>) -> Error {
    Error::new("ReleaseError", message)
}

/// `int(text)`: surrounding whitespace, a sign, single underscores between digits.
fn py_int(text: &str) -> Option<i128> {
    let text = values::strip(text);
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
    {
        return None;
    }
    let mut value: i128 = 0;
    for c in digits.chars().filter(|c| *c != '_') {
        value = value
            .saturating_mul(10)
            .saturating_add(i128::from(c.to_digit(10)?));
    }
    Some(if negative { -value } else { value })
}

/// `tuple(int(part) for part in version.split("."))`, with Python's errors for a value read from a file.
pub fn version_tuple(version: &Value) -> Result<Vec<i128>, Error> {
    let Value::String(version) = version else {
        return Err(Error::new(
            "AttributeError",
            format!(
                "'{}' object has no attribute 'split'",
                values::type_name(version)
            ),
        ));
    };
    version
        .split('.')
        .map(|part| {
            py_int(part).ok_or_else(|| {
                Error::new(
                    "ValueError",
                    format!(
                        "invalid literal for int() with base 10: {}",
                        values::quoted(part)
                    ),
                )
            })
        })
        .collect()
}

fn tuple(version: &str) -> Vec<i128> {
    version_tuple(&Value::String(version.into())).unwrap_or_default()
}

/// The known versions, newest first.
pub fn versions() -> Vec<&'static str> {
    let mut list: Vec<&str> = KNOWN.iter().map(|k| k.0).collect();
    list.sort_by_key(|v| std::cmp::Reverse(tuple(v)));
    list
}

/// The newest version with known sums: what "latest" installs.
pub fn fallback() -> &'static str {
    versions()[0]
}

fn pinned_setup(version: &str, addon: bool) -> Option<&'static str> {
    KNOWN
        .iter()
        .find(|k| k.0 == version)
        .map(|k| if addon { k.2 } else { k.1 })
}

/// The newest version reshade.me links; `ReleaseError` when it cannot be told.
pub async fn latest_version(cancel: &Cancel) -> Result<String, Error> {
    let options = Options {
        limit: MAX_PAGE,
        cancel: Some(cancel.clone()),
        ..Options::hosts(RESHADE_HOSTS)
    };
    let page = dk::net::get(HOME_URL, None, &options)
        .await
        .map_err(|e| error(format!("Could not check for a new ReShade: {e}.")))?;
    newest_linked(&String::from_utf8_lossy(&page))
}

/// The newest version the homepage links.
fn newest_linked(page: &str) -> Result<String, Error> {
    let mut best: Option<&str> = None;
    for found in LINK.captures_iter(page) {
        let v = found.get(1).map_or("", |m| m.as_str());
        if best.is_none_or(|b| tuple(v) > tuple(b)) {
            best = Some(v);
        }
    }
    best.map(str::to_owned)
        .ok_or_else(|| error("reshade.me no longer shows a download link the plugin understands."))
}

/// Folder name of one ReShade build: '6.8.0' or '6.8.0-addon'.
pub fn variant(version: &str, addon: bool) -> String {
    match addon {
        true => format!("{version}-addon"),
        false => version.to_owned(),
    }
}

pub fn dll_path(root: &Path, version: &str, addon: bool, bits: u32) -> PathBuf {
    let name = DLLS.iter().find(|d| d.0 == bits).map_or("", |d| d.1);
    root.join(variant(version, addon)).join(name)
}

pub fn is_complete(folder: &Path) -> bool {
    DLLS.iter().all(|(_, name)| folder.join(name).is_file())
}

/// Bitness from a PE header held in memory, `None` when it is not one.
fn machine(data: &[u8]) -> Option<u32> {
    if data.get(..2) != Some(b"MZ") || data.len() < 64 {
        return None;
    }
    let pe = u32::from_le_bytes(data[0x3C..0x40].try_into().ok()?) as usize;
    if data.get(pe..pe + 4) != Some(b"PE\0\0") {
        return None;
    }
    let raw = data.get(pe + 4..(pe + 6).min(data.len())).unwrap_or(&[]);
    let mut bytes = [0u8; 2];
    bytes[..raw.len()].copy_from_slice(raw);
    machine_bits(u16::from_le_bytes(bytes))
}

/// Write ReShade32.dll and ReShade64.dll from an installer into folder.
fn extract(setup: &Path, folder: &Path) -> Result<(), Error> {
    let unreadable = || error("The download is not a ReShade installer this plugin can read.");
    let file = std::fs::File::open(setup)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|_| unreadable())?;
    for (bits, name) in DLLS {
        let mut member = archive.by_name(name).map_err(|_| unreadable())?;
        if member.size() > MAX_DLL {
            return Err(error(format!(
                "{name} in the installer is larger than expected."
            )));
        }
        let mut data = vec![];
        member.read_to_end(&mut data).map_err(|_| unreadable())?;
        if machine(&data) != Some(bits) {
            return Err(error(format!(
                "{name} in the installer is not a {bits}-bit Windows DLL."
            )));
        }
        // synced: is_complete only sees that the file exists, so a DLL emptied by a power cut would stay
        dk::fs::write_atomic(
            &folder.join(name),
            dk::fs::Content::Bytes(&data),
            &Default::default(),
        )?;
    }
    Ok(())
}

fn rmtree(path: &Path) {
    let _ = std::fs::remove_dir_all(path);
}

/// Download one ReShade build into `root/<variant>/` unless it is there already. Only versions in KNOWN: anything
/// else could not be checked.
pub async fn fetch(root: &Path, version: &str, addon: bool, cancel: &Cancel) -> Result<(), Error> {
    let folder = root.join(variant(version, addon));
    if is_complete(&folder) {
        return Ok(());
    }
    let Some(pinned) = pinned_setup(version, addon) else {
        return Err(error(format!(
            "ReShade {version} has no known SHA-256 in this DeckyReshade version, so it is not installed; it comes \
             with a plugin update."
        )));
    };
    let mut part = folder.clone().into_os_string();
    part.push(".part");
    let part = PathBuf::from(part);
    rmtree(&part);
    std::fs::create_dir_all(&part)?;
    let result = async {
        let setup = part.join("setup.exe");
        let url = format!(
            "https://reshade.me/downloads/ReShade_Setup_{version}{}.exe",
            if addon { "_Addon" } else { "" }
        );
        let options = Options {
            limit: MAX_SETUP,
            deadline: dk::net::MAX_DEADLINE,
            cancel: Some(cancel.clone()),
            ..Options::hosts(RESHADE_HOSTS)
        };
        dk::net::download(&url, &setup, Some(pinned), &options, None)
            .await
            .map_err(|e| error(format!("ReShade {version} could not be downloaded: {e}.")))?;
        let (setup_, part_) = (setup.clone(), part.clone());
        dk::blocking(move || extract(&setup_, &part_)).await?;
        std::fs::remove_file(&setup)?;
        rmtree(&folder);
        std::fs::rename(&part, &folder)?;
        Ok::<(), Error>(())
    }
    .await;
    rmtree(&part);
    result.map_err(|e| match e.is_os() {
        true => error(format!("ReShade could not be saved ({}).", e.shown())),
        false => e,
    })
}

pub fn compiler_path(root: &Path, bits: u32) -> PathBuf {
    root.join(format!("d3dcompiler_47.{bits}.dll"))
}

pub fn autohdr_path(root: &Path, bits: u32) -> PathBuf {
    root.join(format!("AutoHDR.addon{bits}"))
}

/// Download pinned files unless a matching copy is there; only verified files are kept.
async fn fetch_pinned(
    files: &[Pinned],
    base: &str,
    path_for: impl Fn(u32) -> PathBuf,
    what: &str,
    hosts: &[&str],
    cancel: &Cancel,
) -> Result<(), Error> {
    for known in files {
        let path = path_for(known.bits);
        let (kept, size, sha256) = (path.clone(), known.size as u64, known.sha256);
        let current = tokio::task::spawn_blocking(move || {
            std::fs::metadata(&kept).map(|m| m.len()).ok() == Some(size)
                && dk::fs::sha256_file(&kept).is_ok_and(|s| s == sha256)
        })
        .await
        .map_err(|e| Error::new("PanicException", e.to_string()))?;
        if current {
            continue;
        }
        let options = Options {
            limit: known.size,
            cancel: Some(cancel.clone()),
            ..Options::hosts(hosts)
        };
        let url = format!("{base}{}", known.name);
        dk::net::download(&url, &path, Some(known.sha256), &options, None)
            .await
            .map_err(|e: NetError| error(format!("{what} could not be downloaded: {e}.")))?;
    }
    Ok(())
}

/// Microsoft's d3dcompiler_47 for both bitnesses.
pub async fn fetch_compilers(root: &Path, cancel: &Cancel) -> Result<(), Error> {
    fetch_pinned(
        &COMPILERS,
        FXC2,
        |bits| compiler_path(root, bits),
        "The shader compiler",
        COMPILER_HOSTS,
        cancel,
    )
    .await
}

/// The AutoHDR add-on for both bitnesses.
pub async fn fetch_autohdr(root: &Path, cancel: &Cancel) -> Result<(), Error> {
    fetch_pinned(
        &AUTOHDR,
        AUTOHDR_RELEASE,
        |bits| autohdr_path(root, bits),
        "The AutoHDR add-on",
        dk::update::ASSET_HOSTS,
        cancel,
    )
    .await
}

/// Remove ReShade builds other than the folder `keep` (each game holds its own copy).
pub fn prune(root: &Path, keep: &str) {
    let Ok(names) = std::fs::read_dir(root) else {
        return;
    };
    for entry in names.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if BUILD.is_match(name) && name != keep {
            rmtree(&root.join(name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn versions_read_as_in_python() {
        assert_eq!(fallback(), "6.9.0");
        assert_eq!(versions().last(), Some(&"6.3.3"));
        assert_eq!(version_tuple(&json!(" 6.1_0.+2")).unwrap(), [6, 10, 2]);
        assert_eq!(
            version_tuple(&json!("6.x")).unwrap_err().name(),
            "ValueError"
        );
        assert_eq!(
            version_tuple(&json!(6)).unwrap_err().name(),
            "AttributeError"
        );
        assert_eq!(variant("6.8.0", true), "6.8.0-addon");
    }

    #[test]
    fn a_dll_is_one_of_its_claimed_bitness() {
        let mut data = vec![0u8; 0x100];
        data[..2].copy_from_slice(b"MZ");
        data[0x3C] = 0x80;
        data[0x80..0x84].copy_from_slice(b"PE\0\0");
        data[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
        assert_eq!(machine(&data), Some(64));
        data[0x84..0x86].copy_from_slice(&0x14Cu16.to_le_bytes());
        assert_eq!(machine(&data), Some(32));
        assert_eq!(machine(&data[..0x82]), None);
        assert_eq!(machine(b"MZ"), None);
    }

    #[test]
    fn an_installer_gives_both_dlls_or_is_refused() {
        use crate::games::tests::pe;
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("reshade-setup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // as the real one: the ZIP follows a program
        let setup = |files: &[(&str, &[u8])]| {
            let mut w = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
            for (name, data) in files {
                w.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                w.write_all(data).unwrap();
            }
            let path = dir.join("setup.exe");
            let zip = w.finish().unwrap().into_inner();
            std::fs::write(&path, [pe(32, &[]), zip].concat()).unwrap();
            path
        };
        let (d32, d64) = (pe(32, &[]), pe(64, &[]));
        let (n32, n64) = ("ReShade32.dll", "ReShade64.dll");
        extract(&setup(&[(n32, &d32), (n64, &d64)]), &dir).unwrap();
        assert!(is_complete(&dir));
        assert_eq!(std::fs::read(dir.join(n32)).unwrap(), d32);
        for (files, why) in [
            (vec![], "not a ReShade installer"),
            (vec![(n64, &d64[..])], "not a ReShade installer"),
            (vec![(n64, &d32[..]), (n32, &d32[..])], "not a 64-bit"),
        ] {
            let e = extract(&setup(&files), &dir).unwrap_err();
            assert!(e.message().contains(why), "{e}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_builds_no_longer_used_are_pruned() {
        let dir = std::env::temp_dir().join(format!("reshade-prune-{}", std::process::id()));
        let names = ["6.8.0-addon", "6.8.0", "6.7.3-addon.part", "compiler"];
        for name in names {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
        prune(&dir, "6.8.0-addon");
        let left = names.map(|n| dir.join(n).exists());
        assert_eq!(left, [true, false, false, true]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn version_parts_are_whole_numbers_as_in_python() {
        let read = |text: &str| version_tuple(&json!(text)).ok();
        assert_eq!(read("-6.+8.1_000. 7 "), Some(vec![-6, 8, 1000, 7]));
        for bad in ["", "-", "+", "_1", "1_", "1__0", "--1", "6..0"] {
            assert_eq!(read(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_newest_linked_version_wins_in_any_order() {
        let link = |v: &str| format!("<a href=\"/downloads/ReShade_Setup_{v}.exe\">x</a>");
        for versions in [
            ["6.9.0", "6.10.0_Addon", "5.99.99"],
            ["6.10.0", "5.99.99", "6.9.0_Addon"],
            ["5.99.99", "6.9.0", "6.10.0"],
        ] {
            let page = versions.map(link).concat();
            assert_eq!(newest_linked(&page).unwrap(), "6.10.0", "{versions:?}");
        }
        for page in ["", "ReShade 6.10.0", "/downloads/ReShade_Setup_6.10.exe"] {
            let e = newest_linked(page).unwrap_err();
            assert!(e.message().contains("no longer shows"), "{page}: {e}");
        }
    }

    #[test]
    fn each_build_has_its_own_dlls_and_sums() {
        let root = Path::new("r");
        let dll = |addon, bits| dll_path(root, "6.8.0", addon, bits);
        assert_eq!(dll(false, 64), root.join("6.8.0").join("ReShade64.dll"));
        assert_eq!(
            dll(true, 32),
            root.join("6.8.0-addon").join("ReShade32.dll")
        );
        // the start of each installer's sum
        for (version, addon, sum) in [
            ("6.9.0", false, "da0cd5c7"),
            ("6.9.0", true, "838cff90"),
            ("6.8.0", false, "207aea16"),
            ("6.8.0", true, "afe4c8f1"),
            ("6.5.1", false, "c384e894"),
            ("6.5.1", true, "3be16418"),
        ] {
            let found = pinned_setup(version, addon).unwrap();
            assert!(found.starts_with(sum), "{version} {addon}: {found}");
        }
        assert_eq!(pinned_setup("6.8.1", false), None);
    }

    #[test]
    fn only_a_file_with_the_pinned_sum_is_kept() {
        let dir = Scratch::new("pinned");
        let path = dir.file("x.dll", "abc");
        let files = [Pinned {
            bits: 64,
            name: "x.dll",
            size: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        }];
        // a download is refused, so only a file that needs none is accepted
        let fetched = || {
            stopped(async |cancel| {
                let (base, hosts) = ("https://reshade.me/", RESHADE_HOSTS);
                fetch_pinned(&files, base, |_| path.clone(), "It", hosts, cancel).await
            })
        };
        let refused = Err("It could not be downloaded: cancelled.".to_owned());
        assert_eq!(fetched(), Ok(()));
        for other in ["abd", "abcd"] {
            std::fs::write(&path, other).unwrap();
            assert_eq!(fetched(), refused, "{other}");
        }
        std::fs::remove_file(&path).unwrap();
        assert_eq!(fetched(), refused);
    }

    #[test]
    fn nothing_is_fetched_while_the_plugin_stops() {
        let dir = Scratch::new("stopped");
        let root = &dir.0;
        assert_eq!(
            stopped(latest_version).unwrap_err(),
            "Could not check for a new ReShade: cancelled."
        );
        assert_eq!(
            stopped(async |c| fetch(root, "6.8.0", true, c).await).unwrap_err(),
            "ReShade 6.8.0 could not be downloaded: cancelled."
        );
        assert_eq!(
            stopped(async |c| fetch_compilers(root, c).await).unwrap_err(),
            "The shader compiler could not be downloaded: cancelled."
        );
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
    }

    use crate::games::pe_info;
    use crate::games::tests::pe;
    use crate::tests::{Scratch, any_json, cases, stopped};
    use proptest::collection::vec;
    use proptest::prelude::*;
    use proptest::sample::Index;

    /// An installer: a program with a ZIP archive after it.
    fn installer(program: &[u8], files: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write as _;
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        for (name, data) in files {
            let options = zip::write::SimpleFileOptions::default();
            w.start_file(*name, options).unwrap();
            w.write_all(data).unwrap();
        }
        [program, &w.finish().unwrap().into_inner()].concat()
    }

    proptest! {
        #![proptest_config(cases(256))]

        #[test]
        fn a_version_is_its_numbers_or_an_error(
            numbers in vec(any::<u64>(), 1..5),
            text in "[0-9+_ .x٣-]{0,60}",
            other in any_json(),
        ) {
            let parts: Vec<String> = numbers.iter().map(u64::to_string).collect();
            let want: Vec<i128> = numbers.into_iter().map(i128::from).collect();
            prop_assert_eq!(version_tuple(&json!(parts.join("."))).unwrap(), want);
            match version_tuple(&json!(text)) {
                Ok(found) => prop_assert_eq!(found.len(), text.split('.').count()),
                Err(e) => prop_assert_eq!(e.name(), "ValueError"),
            }
            if !other.is_string() {
                let e = version_tuple(&other).unwrap_err();
                prop_assert_eq!(e.name(), "AttributeError");
            }
        }
    }

    proptest! {
        #![proptest_config(cases(64))]

        #[test]
        fn a_damaged_dll_has_the_bitness_its_file_shows(
            wide in any::<bool>(),
            at in any::<Index>(),
            change in vec(any::<u8>(), 1..5),
            bytes in vec(any::<u8>(), 0..100),
        ) {
            let bits = if wide { 64 } else { 32 };
            let good = pe(bits, &["a.dll"]);
            prop_assert_eq!(machine(&good), Some(bits));
            let dir = Scratch::new("machine");
            let at = at.index(0x60); // in the headers
            let mut bad = good.clone();
            bad.splice(at..at + change.len(), change);
            for data in [&good[..at], &bad, &bytes, &[b"MZ", &bytes[..]].concat()] {
                let info = pe_info(&dir.file("x.dll", data));
                prop_assert!(info.is_none_or(|i| machine(data) == Some(i.bits)));
            }
        }

        #[test]
        fn a_damaged_installer_gives_the_right_dlls_or_none(
            program in vec(any::<u8>(), 0..300),
            at in any::<Index>(),
            change in 1..=255u8,
        ) {
            let (d32, d64) = (pe(32, &[]), pe(64, &["a.dll"]));
            let (n32, n64) = ("ReShade32.dll", "ReShade64.dll");
            let data = installer(&program, &[("ReShade32.json", b"{}"), (n32, &d32), (n64, &d64)]);
            let dir = Scratch::new("installer");
            let unpacked = |data: &[u8]| {
                let folder = dir.0.join("out");
                let _ = std::fs::remove_dir_all(&folder);
                std::fs::create_dir(&folder).unwrap();
                let result = extract(&dir.file("setup.exe", data), &folder);
                (result.is_ok(), [n32, n64].map(|n| std::fs::read(folder.join(n)).ok()))
            };
            let want = [Some(d32.clone()), Some(d64.clone())];
            prop_assert!(unpacked(&data) == (true, want.clone()));
            let at = at.index(data.len());
            prop_assert!(unpacked(&data[..at]) == (false, [None, None]), "cut to {at} bytes");
            let mut bad = data;
            bad[at] = bad[at].wrapping_add(change);
            let (ok, files) = unpacked(&bad);
            prop_assert!(!ok || files == want, "byte {at} changed");
            for (found, want) in files.iter().zip(&want) {
                prop_assert!(found.is_none() || found == want, "byte {at} changed");
            }
        }
    }

    #[test]
    fn a_dll_past_the_size_limit_is_refused() {
        let dir = Scratch::new("big-dll");
        let mut data = installer(b"", &[("ReShade64.dll", &pe(64, &[]))]);
        // its size as the archive's directory gives it
        let entry = data.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        data[entry + 24..entry + 28].copy_from_slice(&(MAX_DLL as u32 + 1).to_le_bytes());
        let e = extract(&dir.file("setup.exe", data), &dir.0).unwrap_err();
        assert!(e.message().contains("larger than expected"), "{e}");
    }
}
