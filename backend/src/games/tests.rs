// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
use super::*;

/// A PE image importing the given DLLs (the layout of tests/_pe.py).
fn pe(bits: u32, imports: &[&str]) -> Vec<u8> {
    let dirs = if bits == 32 { 96 } else { 112 };
    let mut opt = vec![0u8; dirs + 16 * 8];
    opt[..2].copy_from_slice(if bits == 32 {
        &[0x0B, 0x01]
    } else {
        &[0x0B, 0x02]
    });
    let (raw_ptr, va) = (0x200usize, 0x1000u32);
    let names_at = (imports.len() + 1) * 20;
    let (mut table, mut names) = (vec![0u8; names_at], vec![]);
    for (i, name) in imports.iter().enumerate() {
        let at = va + (names_at + names.len()) as u32;
        table[i * 20 + 12..i * 20 + 16].copy_from_slice(&at.to_le_bytes());
        names.extend_from_slice(name.as_bytes());
        names.push(0);
    }
    let section = [table.clone(), names].concat();
    if !imports.is_empty() {
        opt[dirs + 8..dirs + 12].copy_from_slice(&va.to_le_bytes());
        opt[dirs + 12..dirs + 16].copy_from_slice(&(table.len() as u32).to_le_bytes());
    }
    let machine: u16 = if bits == 32 { 0x14C } else { 0x8664 };
    let mut image = vec![0u8; 0x40];
    image[..2].copy_from_slice(b"MZ");
    image[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
    image.extend_from_slice(b"PE\0\0");
    for v in [machine, 1] {
        image.extend_from_slice(&v.to_le_bytes());
    }
    image.extend_from_slice(&[0u8; 12]);
    image.extend_from_slice(&(opt.len() as u16).to_le_bytes());
    image.extend_from_slice(&0x22u16.to_le_bytes());
    image.extend_from_slice(&opt);
    let mut header = b".idata\0\0".to_vec();
    for v in [
        section.len() as u32,
        va,
        section.len() as u32,
        raw_ptr as u32,
        0,
        0,
    ] {
        header.extend_from_slice(&v.to_le_bytes());
    }
    header.extend_from_slice(&[0u8; 8]);
    image.extend_from_slice(&header);
    image.resize(raw_ptr, 0);
    image.extend_from_slice(&section);
    image
}

#[test]
fn a_pe_header_and_imports_read_as_in_python() {
    let dir = std::env::temp_dir().join(format!("reshade-games-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("game.exe");
    std::fs::write(&exe, pe(32, &["D3D9.dll", "KERNEL32.dll"])).unwrap();
    let info = pe_info(&exe).unwrap();
    assert_eq!(info.bits, 32);
    assert_eq!(
        info.imports.iter().cloned().collect::<Vec<_>>(),
        ["d3d9.dll", "kernel32.dll"]
    );
    assert_eq!(detect_api(&exe), ("d3d9", "imports"));
    std::fs::write(&exe, b"MZ not a PE").unwrap();
    assert!(pe_info(&exe).is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn executables_score_as_in_python() {
    // values from 1.1.0's _score
    assert_eq!(
        score(
            "Game/Binaries/Win64/Game-Win64-Shipping.exe",
            50 << 20,
            "The Game"
        ),
        535.0
    );
    assert_eq!(score("UnityCrashHandler64.exe", 1 << 20, "x"), -999.0);
}

#[test]
fn a_binary_vdf_reads_as_in_python() {
    let mut data = b"\x00shortcuts\0\x000\0\x02appid\0".to_vec();
    data.extend_from_slice(&(-1294967296i32).to_le_bytes());
    data.extend_from_slice(b"\x01AppName\0Game\0\x07x\0");
    data.extend_from_slice(&[0u8; 8]);
    data.extend_from_slice(b"\x08\x08\x08");
    let (map, _) = binary_map(&data, 0, 0).unwrap();
    let entry = &map["shortcuts"]["0"];
    assert_eq!(
        (entry["appid"].as_i64(), entry["appname"].as_str()),
        (Some(-1294967296), Some("Game"))
    );
    assert!(binary_map(b"\x09x\0", 0, 0).is_none());
}

#[test]
fn a_field_of_another_type_or_a_missing_end_does_not_hide_the_shortcuts() {
    let data = b"\x00shortcuts\0\x000\0\x03f\0\x08\x08\x08\x08\x0An\0\x08\x08\x08\x08\x08\x08\x08\x08\x02appid\0\x07\0\0\0\x08";
    let (map, _) = binary_map(data, 0, 0).unwrap();
    assert_eq!(map["shortcuts"]["0"], json!({"appid": 7}));
}
