//! Product-key backup. Decodes the Windows product key from the machine's own
//! `DigitalProductId` registry value (the standard Base-24 decode) and records the Windows
//! edition and installation id, into a text file. This reads only the local machine's own
//! licensing registry.

use anyhow::Result;
use std::path::Path;

#[cfg(windows)]
mod imp {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn reg_binary(subkey: &str, value: &str) -> Option<Vec<u8>> {
        let sk = wide(subkey);
        let v = wide(value);
        let mut size: u32 = 0;
        unsafe {
            let rc = RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(sk.as_ptr()),
                PCWSTR(v.as_ptr()),
                RRF_RT_REG_BINARY,
                None,
                None,
                Some(&mut size),
            );
            if rc != ERROR_SUCCESS || size == 0 {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            let rc = RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(sk.as_ptr()),
                PCWSTR(v.as_ptr()),
                RRF_RT_REG_BINARY,
                None,
                Some(buf.as_mut_ptr() as *mut _),
                Some(&mut size),
            );
            if rc != ERROR_SUCCESS {
                return None;
            }
            buf.truncate(size as usize);
            Some(buf)
        }
    }

    fn reg_sz(subkey: &str, value: &str) -> Option<String> {
        let sk = wide(subkey);
        let v = wide(value);
        let mut size: u32 = 0;
        unsafe {
            let rc = RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(sk.as_ptr()),
                PCWSTR(v.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut size),
            );
            if rc != ERROR_SUCCESS || size == 0 {
                return None;
            }
            let mut buf = vec![0u16; (size as usize) / 2];
            let rc = RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(sk.as_ptr()),
                PCWSTR(v.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut _),
                Some(&mut size),
            );
            if rc != ERROR_SUCCESS {
                return None;
            }
            let s = String::from_utf16_lossy(&buf);
            Some(s.trim_end_matches('\0').to_string())
        }
    }

    pub fn gather() -> String {
        let nt = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        let mut out = String::from("SafeHarbor — product keys (this machine)\n\n");
        if let Some(name) = reg_sz(nt, "ProductName") {
            out.push_str(&format!("Windows edition: {name}\n"));
        }
        if let Some(id) = reg_sz(nt, "ProductId") {
            out.push_str(&format!("Product ID: {id}\n"));
        }
        let digital = reg_binary(nt, "DigitalProductId4").or_else(|| reg_binary(nt, "DigitalProductId"));
        match digital {
            Some(bytes) => match super::decode_product_key(&bytes) {
                Some(key) => out.push_str(&format!("Windows product key: {key}\n")),
                None => out.push_str("Windows product key: (could not decode DigitalProductId)\n"),
            },
            None => out.push_str("Windows product key: (DigitalProductId not present; OEM/digital license)\n"),
        }
        out.push_str(
            "\nNote: modern Windows often uses a digital license tied to the hardware/Microsoft\n\
             account rather than a typed key, so a key may be absent. Office keys are stored\n\
             per-install and are not always recoverable from the registry.\n",
        );
        out
    }
}

/// Classic Base-24 decode of a `DigitalProductId` blob (bytes 52..67 hold the key material).
/// Handles the Windows 8+ variant where the key is partly numeric (the "N" in the last group).
pub fn decode_product_key(digital: &[u8]) -> Option<String> {
    if digital.len() < 67 {
        return None;
    }
    const CHARS: &[u8] = b"BCDFGHJKMPQRTVWXY2346789";
    let mut key = digital[52..67].to_vec();
    let is_win8 = ((key[14] / 6) & 1) != 0;
    key[14] = (key[14] & 0xF7) | (((is_win8 as u8) & 2) << 2);

    let mut decoded = vec![0u8; 29];
    let mut last = 0usize;
    for i in (0..25).rev() {
        let mut current = 0u32;
        for j in (0..15).rev() {
            current = (current << 8) | key[j] as u32;
            key[j] = (current / 24) as u8;
            current %= 24;
        }
        last = current as usize;
        decoded[i] = CHARS[current as usize];
    }

    let s: Vec<u8> = if is_win8 {
        let first = decoded.remove(0);
        // 'N' is inserted at position `last`.
        let mut v = decoded;
        v.insert(last, first);
        // marker char for the inserted 'N'
        v.insert(last, b'N');
        v.truncate(25);
        v
    } else {
        decoded.truncate(25);
        decoded
    };

    // group into 5x5 with dashes
    let mut out = String::new();
    for (i, c) in s.iter().enumerate() {
        if i > 0 && i % 5 == 0 {
            out.push('-');
        }
        out.push(*c as char);
    }
    Some(out)
}

pub fn export(dir: &Path) -> Result<()> {
    #[cfg(windows)]
    let text = imp::gather();
    #[cfg(not(windows))]
    let text = String::from("Product-key export is only available on Windows.\n");
    std::fs::write(dir.join("product-keys.txt"), text)?;
    Ok(())
}
