//! Writes the SafeHarbor icon and embeds it, with Win32 version information,
//! into the Windows executable.

#[path = "src/icon_art.rs"]
mod icon_art;

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon_art.rs");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set by cargo"));
    let ico_path = out_dir.join("safeharbor.ico");
    fs::write(&ico_path, ico_bytes(&[16, 24, 32, 48, 64, 128, 256])).expect("write safeharbor.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
        let icon = ico_path.to_string_lossy().replace('\\', "/");
        let mut res = winresource::WindowsResource::new();
        res.set_icon(&icon)
            .set("ProductName", "SafeHarbor")
            .set("FileDescription", "SafeHarbor Backup")
            .set("CompanyName", "flyingpengz")
            .set("LegalCopyright", "Copyright (c) 2026 flyingpengz")
            .set("OriginalFilename", "safeharbor.exe")
            .set("InternalName", "safeharbor")
            .set("ProductVersion", &version)
            .set("FileVersion", &version);
        res.compile().expect("embed Windows resources (icon and version info)");
    }
}

/// Builds a multi-size .ico file using 32-bit BMP entries.
fn ico_bytes(sizes: &[u32]) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes.iter().map(|&s| bmp_entry(s)).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type: icon
    out.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (s, img) in sizes.iter().zip(&images) {
        let dim = if *s >= 256 { 0u8 } else { *s as u8 };
        out.push(dim); // width
        out.push(dim); // height
        out.push(0); // palette colours
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(img.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += img.len() as u32;
    }
    for img in images {
        out.extend_from_slice(&img);
    }
    out
}

fn bmp_entry(size: u32) -> Vec<u8> {
    let rgba = icon_art::render(size);
    let mask_row = size.div_ceil(32) * 4;
    let xor_len = size * size * 4;
    let and_len = mask_row * size;
    let mut out = Vec::with_capacity((40 + xor_len + and_len) as usize);
    out.extend_from_slice(&40u32.to_le_bytes()); // header size
    out.extend_from_slice(&(size as i32).to_le_bytes());
    out.extend_from_slice(&((size * 2) as i32).to_le_bytes()); // XOR + AND masks
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bit count
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(xor_len + and_len).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]); // resolution and palette fields
    // Pixels bottom-up, BGRA.
    for y in (0..size).rev() {
        for x in 0..size {
            let i = ((y * size + x) * 4) as usize;
            out.extend_from_slice(&[rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
        }
    }
    // AND mask: all zero, transparency comes from the alpha channel.
    out.resize(out.len() + and_len as usize, 0);
    out
}
