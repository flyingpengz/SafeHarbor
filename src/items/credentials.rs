//! Saved browser password backup (Chromium family: Chrome, Edge, Brave, Vivaldi, ...).
//!
//! This decrypts the current user's own saved logins so they can be carried to a new machine,
//! writing one CSV per browser profile into the staging folder. It reads only this user's own
//! browser data under their profile, using the same DPAPI + AES-GCM scheme the browser itself
//! uses. Nothing leaves the machine.

use anyhow::Result;
use base64::Engine;
use std::path::{Path, PathBuf};

use crate::util::expand_env;

/// (label, User Data root) for each installed Chromium browser.
fn chromium_roots() -> Vec<(&'static str, PathBuf)> {
    [
        ("Chrome", "%LOCALAPPDATA%\\Google\\Chrome\\User Data"),
        ("Edge", "%LOCALAPPDATA%\\Microsoft\\Edge\\User Data"),
        ("Brave", "%LOCALAPPDATA%\\BraveSoftware\\Brave-Browser\\User Data"),
        ("Vivaldi", "%LOCALAPPDATA%\\Vivaldi\\User Data"),
        ("Chromium", "%LOCALAPPDATA%\\Chromium\\User Data"),
    ]
    .into_iter()
    .map(|(n, p)| (n, PathBuf::from(expand_env(p))))
    .filter(|(_, p)| p.exists())
    .collect()
}

pub fn export_browser_passwords(out_dir: &Path) -> Result<()> {
    let mut wrote_any = false;
    for (label, root) in chromium_roots() {
        let key = match load_profile_key(&root) {
            Some(k) => k,
            None => continue,
        };
        if let Ok(read) = std::fs::read_dir(&root) {
            for entry in read.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                if !(name == "Default" || name.starts_with("Profile ")) {
                    continue;
                }
                let login_db = p.join("Login Data");
                if !login_db.exists() {
                    continue;
                }
                let csv = out_dir.join(format!("{label}_{name}.csv").replace(' ', "_"));
                match export_profile(&login_db, &key, &csv) {
                    Ok(n) if n > 0 => wrote_any = true,
                    _ => {}
                }
            }
        }
    }
    if !wrote_any {
        std::fs::write(
            out_dir.join("README.txt"),
            "No saved browser passwords were exported (no supported browser with stored logins, \
             or they could not be decrypted on this account).\n",
        )?;
    }
    Ok(())
}

/// Read and DPAPI-decrypt the profile's AES key from `Local State`.
fn load_profile_key(root: &Path) -> Option<[u8; 32]> {
    let local_state = root.join("Local State");
    let text = std::fs::read_to_string(local_state).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    let b64 = json
        .get("os_crypt")?
        .get("encrypted_key")?
        .as_str()?;
    let blob = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    // Strip the 5-byte "DPAPI" prefix.
    if blob.len() <= 5 || &blob[..5] != b"DPAPI" {
        return None;
    }
    let key = dpapi_unprotect(&blob[5..])?;
    key.try_into().ok()
}

/// Export one profile's logins to a CSV. Returns the number of rows written.
fn export_profile(login_db: &Path, key: &[u8; 32], csv_out: &Path) -> Result<u64> {
    // Copy the DB first: the browser keeps it open with a lock.
    let tmp = csv_out.with_extension("logindb.tmp");
    std::fs::copy(login_db, &tmp)?;
    let result = (|| -> Result<u64> {
        let conn = rusqlite::Connection::open_with_flags(
            &tmp,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let mut stmt =
            conn.prepare("SELECT origin_url, username_value, password_value FROM logins")?;
        let rows = stmt.query_map([], |row| {
            let url: String = row.get(0)?;
            let user: String = row.get(1)?;
            let pw: Vec<u8> = row.get(2)?;
            Ok((url, user, pw))
        })?;

        let mut w = String::from("url,username,password\n");
        let mut count = 0u64;
        for r in rows.flatten() {
            let (url, user, enc) = r;
            let pw = decrypt_password(&enc, key).unwrap_or_default();
            w.push_str(&format!(
                "{},{},{}\n",
                csv_field(&url),
                csv_field(&user),
                csv_field(&pw)
            ));
            count += 1;
        }
        if count > 0 {
            std::fs::write(csv_out, w)?;
        }
        Ok(count)
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}

/// Decrypt one stored password. `v10`/`v11` = AES-256-GCM with the profile key; otherwise the
/// legacy DPAPI form.
fn decrypt_password(blob: &[u8], key: &[u8; 32]) -> Option<String> {
    if blob.len() > 3 && (&blob[..3] == b"v10" || &blob[..3] == b"v11") {
        use aes_gcm::aead::{Aead, KeyInit};
        use aes_gcm::{Aes256Gcm, Key, Nonce};
        if blob.len() < 3 + 12 + 16 {
            return None;
        }
        let nonce = &blob[3..15];
        let ct = &blob[15..];
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
        let pt = cipher.decrypt(Nonce::from_slice(nonce), ct).ok()?;
        String::from_utf8(pt).ok()
    } else {
        let pt = dpapi_unprotect(blob)?;
        String::from_utf8(pt).ok()
    }
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

#[cfg(windows)]
fn dpapi_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    unsafe {
        let mut input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(&mut input, None, None, None, None, 0, &mut output).ok()?;
        let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
        let owned = slice.to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData as *mut _)));
        Some(owned)
    }
}

#[cfg(not(windows))]
fn dpapi_unprotect(_data: &[u8]) -> Option<Vec<u8>> {
    None
}
