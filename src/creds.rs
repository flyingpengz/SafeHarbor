//! "Passwords & keys" gatherers for backup and migration of the current machine's own data.
//!
//! These read only this computer's / this user's own stores — the Windows product key from the
//! local registry, and the saved logins from this user's own browser profiles — and write them
//! into a staging folder that the backup then copies. Nothing is sent anywhere. This is the usual
//! "carry my logins and licence to a new PC" migration feature.

use std::path::Path;

/// A readable report of the Windows product key and edition, decoded from this machine's registry.
pub fn product_key_report() -> String {
    #[cfg(windows)]
    {
        let nt = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        let mut out = String::from("SafeHarbor - Windows product key (this machine)\n\n");
        if let Some(name) = reg_sz(nt, "ProductName") {
            out.push_str(&format!("Windows edition: {name}\n"));
        }
        if let Some(id) = reg_sz(nt, "ProductId") {
            out.push_str(&format!("Product ID: {id}\n"));
        }
        let digital = reg_binary(nt, "DigitalProductId4").or_else(|| reg_binary(nt, "DigitalProductId"));
        match digital.as_deref().and_then(decode_product_key) {
            Some(key) => out.push_str(&format!("Windows product key: {key}\n")),
            None => out.push_str("Windows product key: (not a typed key - this PC uses a digital licence tied to the hardware or a Microsoft account)\n"),
        }
        out.push_str("\nNote: modern Windows and Office often use digital licences rather than a typed key, so a key may be absent.\n");
        out
    }
    #[cfg(not(windows))]
    {
        String::from("Product-key export is only available on Windows.\n")
    }
}

/// Classic Base-24 decode of a `DigitalProductId` blob (bytes 52..67 hold the key material),
/// handling the Windows 8+ variant where part of the key is numeric.
#[cfg(any(windows, test))]
fn decode_product_key(digital: &[u8]) -> Option<String> {
    if digital.len() < 67 {
        return None;
    }
    const CHARS: &[u8] = b"BCDFGHJKMPQRTVWXY2346789";
    let mut key = digital[52..67].to_vec();
    let is_win8 = ((key[14] / 6) & 1) != 0;
    key[14] = (key[14] & 0xF7) | (((is_win8 as u8) & 2) << 2);

    let mut decoded = vec![0u8; 25];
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

    let chars: Vec<u8> = if is_win8 {
        // Windows 8+: drop the first character and put an "N" after the first `last` characters.
        let mut v = decoded[1..].to_vec();
        v.insert(last, b'N');
        v
    } else {
        decoded.truncate(25);
        decoded
    };
    let mut out = String::new();
    for (i, c) in chars.iter().enumerate() {
        if i > 0 && i % 5 == 0 {
            out.push('-');
        }
        out.push(*c as char);
    }
    Some(out)
}

/// Export saved logins from this user's own Chromium browsers, one CSV per profile, so they can
/// be carried to a new machine. Writes a short note if there's nothing to export.
pub fn export_browser_passwords(out_dir: &Path) -> std::result::Result<(), String> {
    #[cfg(windows)]
    {
        let mut wrote_any = false;
        for (label, root) in chromium_roots() {
            let Some(key) = load_profile_key(&root) else { continue };
            if let Ok(read) = std::fs::read_dir(&root) {
                for entry in read.flatten() {
                    let p = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();
                    if !p.is_dir() || !(name == "Default" || name.starts_with("Profile ")) {
                        continue;
                    }
                    let login_db = p.join("Login Data");
                    if !login_db.exists() {
                        continue;
                    }
                    let csv = out_dir.join(format!("{label}_{name}.csv").replace(' ', "_"));
                    if let Ok(n) = export_profile(&login_db, &key, &csv) {
                        wrote_any |= n > 0;
                    }
                }
            }
        }
        if !wrote_any {
            std::fs::write(
                out_dir.join("README.txt"),
                "No saved browser passwords were exported (no supported browser with stored logins, or they could not be read on this account).\n",
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = out_dir;
        Ok(())
    }
}

#[cfg(windows)]
fn chromium_roots() -> Vec<(&'static str, std::path::PathBuf)> {
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    [
        ("Chrome", r"Google\Chrome\User Data"),
        ("Edge", r"Microsoft\Edge\User Data"),
        ("Brave", r"BraveSoftware\Brave-Browser\User Data"),
        ("Vivaldi", r"Vivaldi\User Data"),
        ("Chromium", r"Chromium\User Data"),
    ]
    .into_iter()
    .map(|(n, p)| (n, Path::new(&local).join(p)))
    .filter(|(_, p)| p.exists())
    .collect()
}

/// Read and DPAPI-decrypt a profile's AES key from `Local State`.
#[cfg(windows)]
fn load_profile_key(root: &Path) -> Option<[u8; 32]> {
    use base64::Engine;
    let text = std::fs::read_to_string(root.join("Local State")).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    let b64 = json.get("os_crypt")?.get("encrypted_key")?.as_str()?;
    let blob = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    if blob.len() <= 5 || &blob[..5] != b"DPAPI" {
        return None;
    }
    dpapi_unprotect(&blob[5..])?.try_into().ok()
}

/// Export one profile's logins to CSV. Returns the number of rows written.
#[cfg(windows)]
fn export_profile(login_db: &Path, key: &[u8; 32], csv_out: &Path) -> std::result::Result<u64, String> {
    // The browser keeps the DB locked, so copy it first.
    let tmp = csv_out.with_extension("logindb.tmp");
    std::fs::copy(login_db, &tmp).map_err(|e| e.to_string())?;
    let result = (|| -> std::result::Result<u64, String> {
        let conn = rusqlite::Connection::open_with_flags(&tmp, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
        let mut stmt = conn.prepare("SELECT origin_url, username_value, password_value FROM logins").map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                let url: String = row.get(0)?;
                let user: String = row.get(1)?;
                let pw: Vec<u8> = row.get(2)?;
                Ok((url, user, pw))
            })
            .map_err(|e| e.to_string())?;
        let mut w = String::from("url,username,password\n");
        let mut count = 0u64;
        let mut unreadable = 0u64;
        for r in rows.flatten() {
            let (url, user, enc) = r;
            // Skip logins whose password can't be decrypted (newer browser encryption) rather than
            // writing them with an empty password.
            let pw = if enc.is_empty() {
                // A login saved without a password.
                String::new()
            } else {
                match decrypt_password(&enc, key) {
                    Some(pw) => pw,
                    None => {
                        unreadable += 1;
                        continue;
                    }
                }
            };
            w.push_str(&format!("{},{},{}\n", csv_field(&url), csv_field(&user), csv_field(&pw)));
            count += 1;
        }
        if count > 0 {
            std::fs::write(csv_out, w).map_err(|e| e.to_string())?;
        }
        if unreadable > 0 {
            let note = csv_out.with_extension("NOT-EXPORTED.txt");
            let _ = std::fs::write(
                &note,
                format!("{unreadable} saved password(s) in this browser profile use the browser's newer encryption and could not be exported.\r\nUse the browser's own Export passwords option for those.\r\n"),
            );
        }
        Ok(count)
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}

/// Decrypt one stored password: `v10`/`v11` is AES-256-GCM with the profile key; older is DPAPI.
#[cfg(windows)]
fn decrypt_password(blob: &[u8], key: &[u8; 32]) -> Option<String> {
    if blob.len() > 3 && (&blob[..3] == b"v10" || &blob[..3] == b"v11") {
        use aes_gcm::aead::{Aead, KeyInit};
        use aes_gcm::{Aes256Gcm, Key, Nonce};
        if blob.len() < 3 + 12 + 16 {
            return None;
        }
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
        let pt = cipher.decrypt(Nonce::from_slice(&blob[3..15]), &blob[15..]).ok()?;
        String::from_utf8(pt).ok()
    } else {
        String::from_utf8(dpapi_unprotect(blob)?).ok()
    }
}

#[cfg(windows)]
fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

#[cfg(windows)]
fn dpapi_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        if CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut output) == 0 {
            return None;
        }
        let owned = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData as *mut core::ffi::c_void);
        Some(owned)
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn reg_binary(subkey: &str, value: &str) -> Option<Vec<u8>> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY};
    let (sk, v) = (wide(subkey), wide(value));
    let mut size: u32 = 0;
    unsafe {
        if RegGetValueW(HKEY_LOCAL_MACHINE, sk.as_ptr(), v.as_ptr(), RRF_RT_REG_BINARY, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) != 0 || size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if RegGetValueW(HKEY_LOCAL_MACHINE, sk.as_ptr(), v.as_ptr(), RRF_RT_REG_BINARY, std::ptr::null_mut(), buf.as_mut_ptr() as *mut core::ffi::c_void, &mut size) != 0 {
            return None;
        }
        buf.truncate(size as usize);
        Some(buf)
    }
}

#[cfg(windows)]
fn reg_sz(subkey: &str, value: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let (sk, v) = (wide(subkey), wide(value));
    let mut size: u32 = 0;
    unsafe {
        if RegGetValueW(HKEY_LOCAL_MACHINE, sk.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) != 0 || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize) / 2];
        if RegGetValueW(HKEY_LOCAL_MACHINE, sk.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as *mut core::ffi::c_void, &mut size) != 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf).trim_end_matches('\0').to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::decode_product_key;

    /// A blob whose key bytes are all zero decodes to all "B" (the first base-24 symbol).
    #[test]
    fn product_key_shape() {
        let blob = vec![0u8; 80];
        let key = decode_product_key(&blob).unwrap();
        assert_eq!(key, "BBBBB-BBBBB-BBBBB-BBBBB-BBBBB");
    }

    /// Windows 8+ keys: one "N" is inserted and the length stays 25 characters.
    #[test]
    fn product_key_win8_has_one_n() {
        let mut blob = vec![0u8; 80];
        blob[66] = 0x08; // sets the Windows 8 flag (bit 3)
        let key = decode_product_key(&blob).unwrap();
        assert_eq!(key.len(), 29);
        assert_eq!(key.matches('N').count(), 1);
        assert!(key.starts_with('N'));
    }
}
