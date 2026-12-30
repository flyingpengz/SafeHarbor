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
        product_key_report_from("SOFTWARE", "this machine")
    }
    #[cfg(not(windows))]
    {
        String::from("Product-key export is only available on Windows.\n")
    }
}

/// The same report from any Windows' SOFTWARE registry, opened at `HKLM\<software>`.
#[cfg(windows)]
pub fn product_key_report_from(software: &str, whose: &str) -> String {
    let nt = &format!(r"{software}\Microsoft\Windows NT\CurrentVersion");
    let mut out = format!("SafeHarbor - Windows product key ({whose})\n\n");
    let build = reg_sz(nt, "CurrentBuild").unwrap_or_default();
    if let Some(name) = reg_sz(nt, "ProductName") {
        out.push_str(&format!("Windows edition: {}\n", edition_name(&name, &build)));
    }
    if let Some(id) = reg_sz(nt, "ProductId") {
        out.push_str(&format!("Product ID: {id}\n"));
    }
    // DigitalProductId4 is the newer layout, with the key material further in.
    let key = reg_binary(nt, "DigitalProductId4")
        .and_then(|b| decode_key_at(&b, 0x328))
        .filter(|k| !blank_key(k))
        .or_else(|| reg_binary(nt, "DigitalProductId").and_then(|b| decode_product_key(&b)).filter(|k| !blank_key(k)));
    match &key {
        Some(key) if generic_key(key) => out.push_str(&format!(
            "Windows product key: {key}\n  This is Microsoft's public placeholder key, not one bought for this PC. It usually means a digital licence tied to its hardware or a Microsoft account, or a company's volume licence.\n"
        )),
        Some(key) => out.push_str(&format!("Windows product key: {key}\n")),
        None => out.push_str("Windows product key: (not a typed key - this PC uses a digital licence tied to the hardware or a Microsoft account)\n"),
    }
    // Windows' own copy: often the key from before an upgrade or a digital licence.
    if let Some(backup) = reg_sz(&format!(r"{nt}\SoftwareProtectionPlatform"), "BackupProductKeyDefault").filter(|b| !b.is_empty() && !generic_key(b) && key.as_ref() != Some(b)) {
        out.push_str(&format!("Another key Windows has saved: {backup}\n"));
    }
    out.push_str("\nNote: modern Windows and Office often use digital licences rather than a typed key, so a key may be absent.\n");
    out
}

/// Windows 11 still calls itself "Windows 10" in the registry; the build number tells them apart.
#[cfg(any(windows, test))]
fn edition_name(name: &str, build: &str) -> String {
    if build.parse::<u32>().is_ok_and(|b| b >= 22000) { name.replacen("Windows 10", "Windows 11", 1) } else { name.to_string() }
}

/// The keys Microsoft publishes for installing Windows 10 and 11 without a licence. PCs with a
/// digital or volume licence have one of these, and it activates nothing on another PC.
#[cfg(any(windows, test))]
fn generic_key(key: &str) -> bool {
    const GENERIC: [&str; 11] = [
        "YTMG3-N6DKC-DKB77-7M9GH-8HVX7", // Home
        "4CPRK-NM3K3-X6XXQ-RXX86-WXCHW", // Home N
        "BT79Q-G7N6G-PGBYW-4YWX6-6F4BT", // Home Single Language
        "VK7JG-NPHTM-C97JM-9MPGT-3V66T", // Pro
        "2B87N-8KFHP-DKV6R-Y2C8J-PKCKT", // Pro N
        "DXG7C-N36C4-C4HTG-X4T3X-2YV77", // Pro for Workstations
        "8PTT6-RNW4C-6V7J2-C2D3X-MHBPB", // Pro Education
        "YNMGQ-8RYV3-4PGQ3-C8XTP-7CFBY", // Education
        "XGVPP-NMH47-7TTHJ-W3FW7-8HV2C", // Enterprise
        "W269N-WFGWX-YVC9B-4J6C9-T83GX", // Pro, volume licence
        "NPPR9-FWDCX-D2C8J-H872K-2YT43", // Enterprise, volume licence
    ];
    GENERIC.contains(&key)
}

/// An empty key field decodes to all "B".
#[cfg(any(windows, test))]
fn blank_key(key: &str) -> bool {
    key.chars().all(|c| c == 'B' || c == '-')
}

/// Classic Base-24 decode of a `DigitalProductId` blob (bytes 52..67 hold the key material),
/// handling the Windows 8+ variant where part of the key is numeric.
#[cfg(any(windows, test))]
fn decode_product_key(digital: &[u8]) -> Option<String> {
    decode_key_at(digital, 52)
}

/// Same decode, with the key material at another offset (Office 2010 and 2013 keep it at 0x328).
#[cfg(any(windows, test))]
fn decode_key_at(digital: &[u8], offset: usize) -> Option<String> {
    if digital.len() < offset + 15 {
        return None;
    }
    const CHARS: &[u8] = b"BCDFGHJKMPQRTVWXY2346789";
    let mut key = digital[offset..offset + 15].to_vec();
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
            // Opera keeps its one profile in the top folder; the others use Default, Profile 1, ...
            let mut profiles: Vec<(String, std::path::PathBuf)> = Vec::new();
            if root.join("Login Data").exists() {
                profiles.push(("Default".into(), root.clone()));
            }
            if let Ok(read) = std::fs::read_dir(&root) {
                for entry in read.flatten() {
                    let p = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();
                    if p.is_dir() && (name == "Default" || name.starts_with("Profile ")) {
                        profiles.push((name, p));
                    }
                }
            }
            for (name, p) in profiles {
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
        // Firefox and the browsers built on it keep their own key store in the profile.
        let appdata = std::env::var("APPDATA").unwrap_or_default();
        let mut wrote = 0usize;
        let mut notes = String::new();
        for (label, rel) in [
            ("Firefox", r"Mozilla\Firefox\Profiles"),
            ("Waterfox", r"Waterfox\Profiles"),
            ("LibreWolf", r"librewolf\Profiles"),
            ("SeaMonkey", r"Mozilla\SeaMonkey\Profiles"),
            ("PaleMoon", r"Moonchild Productions\Pale Moon\Profiles"),
            ("IceDragon", r"Comodo\IceDragon\Profiles"),
        ] {
            mozilla_export(label, &Path::new(&appdata).join(rel), out_dir, &mut wrote, &mut notes);
        }
        wrote_any |= wrote > 0;
        if !notes.is_empty() {
            let _ = std::fs::write(out_dir.join("Firefox-NOT-EXPORTED.txt"), notes);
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
    let roaming = std::env::var("APPDATA").unwrap_or_default();
    let in_local = [
        ("Chrome", r"Google\Chrome\User Data"),
        ("Edge", r"Microsoft\Edge\User Data"),
        ("Brave", r"BraveSoftware\Brave-Browser\User Data"),
        ("Vivaldi", r"Vivaldi\User Data"),
        ("Chromium", r"Chromium\User Data"),
        ("ComodoDragon", r"Comodo\Dragon\User Data"),
        ("Epic", r"Epic Privacy Browser\User Data"),
        ("Avast", r"AVAST Software\Browser\User Data"),
        ("AVG", r"AVG\Browser\User Data"),
        ("360Browser", r"360Chrome\Chrome\User Data"),
        ("Maxthon", r"Maxthon\Application\User Data"),
    ]
    .map(|(n, p)| (n, Path::new(&local).join(p)));
    let in_roaming = [("Opera", r"Opera Software\Opera Stable"), ("OperaGX", r"Opera Software\Opera GX Stable")].map(|(n, p)| (n, Path::new(&roaming).join(p)));
    in_local.into_iter().chain(in_roaming).filter(|(_, p)| p.exists()).collect()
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
                format!("{unreadable} saved password(s) in this browser profile are not in this backup: only the browser itself can export them.\r\nFor Chrome and Edge, back up again and click \"Open browser\" in the window that opens after Launch (SafeHarbor 0.5.4 or newer). In other browsers, use their own Export passwords option.\r\n"),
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

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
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
pub fn reg_sz(subkey: &str, value: &str) -> Option<String> {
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

// ------------------------------------------------------------------ Office & QuickBooks keys

/// A readable report of the Office licences on this PC (and QuickBooks licence numbers).
/// Office 2010 and 2013 keep the whole key in the registry; newer Office only shows the last five
/// characters (and Microsoft 365 is tied to the person's Microsoft account, not a key).
pub fn office_key_report() -> String {
    let mut out = String::from("SafeHarbor - Office & QuickBooks licences (this machine)\r\n\r\n");
    #[cfg(windows)]
    {
        let script = r#"
foreach ($r in 'HKLM:\SOFTWARE\Microsoft\Office','HKLM:\SOFTWARE\WOW6432Node\Microsoft\Office') {
  Get-ChildItem "$r\*\Registration\*" -ErrorAction SilentlyContinue | ForEach-Object {
    $p = Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue
    if ($p.DigitalProductID) {
      $n = if ($p.ProductName) { $p.ProductName } elseif ($p.ConvertToEdition) { $p.ConvertToEdition } else { $_.PSChildName }
      'REG|' + $n + '|' + (($p.DigitalProductID | ForEach-Object { $_.ToString('x2') }) -join '')
    }
  }
}
Get-CimInstance SoftwareLicensingProduct -Filter "PartialProductKey IS NOT NULL" -ErrorAction SilentlyContinue |
  Where-Object { $_.Name -like '*Office*' } | ForEach-Object { 'LIC|' + $_.Name + '|' + $_.PartialProductKey + '|' + $_.LicenseStatus }
Get-CimInstance OfficeSoftwareProtectionProduct -Filter "PartialProductKey IS NOT NULL" -ErrorAction SilentlyContinue |
  ForEach-Object { 'LIC|' + $_.Name + '|' + $_.PartialProductKey + '|' + $_.LicenseStatus }
"#;
        let text = crate::system::run_powershell(script).unwrap_or_default();
        let mut any = false;
        for line in text.lines() {
            let parts: Vec<&str> = line.trim().split('|').collect();
            match parts.as_slice() {
                ["REG", name, hex] => {
                    let blob = unhex(hex);
                    // Office 2010/2013 hold the key at 0x328; Office 2007 and older at 52.
                    if let Some(key) = decode_key_at(&blob, 0x328).or_else(|| decode_key_at(&blob, 52)) {
                        if blank_key(&key) {
                            continue;
                        }
                        out.push_str(&format!("{name}\r\n  Product key: {key}\r\n\r\n"));
                        any = true;
                    }
                }
                ["LIC", name, partial, status] => {
                    let state = match *status {
                        "1" => "licensed",
                        "0" => "not licensed",
                        _ => "grace period or notification",
                    };
                    out.push_str(&format!("{name}\r\n  Last 5 characters of the key: {partial} ({state})\r\n\r\n"));
                    any = true;
                }
                _ => {}
            }
        }
        if !any {
            out.push_str("No Office product key was found (Microsoft 365 and most newer Office versions are tied to a Microsoft account instead).\r\n\r\n");
        }
    }
    let qb = std::path::Path::new(&std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into())).join(r"Common Files\Intuit\QuickBooks\qbregistration.dat");
    if let Ok(xml) = std::fs::read_to_string(&qb) {
        let found = quickbooks_licences(&xml);
        if found.is_empty() {
            out.push_str("QuickBooks: registration file found, but no licence numbers in it.\r\n");
        }
        for (version, flavor, licence, install_id, product) in found {
            out.push_str(&format!("QuickBooks {version} {flavor}\r\n  Licence number: {licence}\r\n"));
            if !product.is_empty() {
                out.push_str(&format!("  Product number: {product}\r\n"));
            }
            if !install_id.is_empty() {
                out.push_str(&format!("  Install ID: {install_id}\r\n"));
            }
            out.push_str("\r\n");
        }
    }
    out
}

/// (version, edition, licence number, install ID, product number) from QuickBooks' qbregistration.dat.
pub fn quickbooks_licences(xml: &str) -> Vec<(String, String, String, String, String)> {
    let mut out = Vec::new();
    let (mut version, mut flavor) = (String::new(), String::new());
    let (mut licence, mut install, mut product) = (String::new(), String::new(), String::new());
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        let Some(end) = rest[start..].find('>') else { break };
        let tag = &rest[start + 1..start + end];
        let after = &rest[start + end + 1..];
        let name = tag.trim_start_matches('/').split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        let closing = tag.starts_with('/');
        let text = || after.split('<').next().unwrap_or("").trim().to_string();
        let attr = |a: &str| {
            let key = format!("{a}=\"");
            let lower = tag.to_ascii_lowercase();
            lower.find(&key).map(|i| tag[i + key.len()..].split('"').next().unwrap_or("").to_string()).unwrap_or_default()
        };
        match (name.as_str(), closing) {
            ("version", false) => version = attr("number"),
            ("flavor", false) => {
                flavor = attr("name");
                licence.clear();
                install.clear();
                product.clear();
            }
            ("licensenumber", false) => licence = text(),
            ("installid", false) => install = text(),
            ("productnum" | "productnumber", false) => product = text(),
            ("flavor", true) => {
                if !licence.is_empty() {
                    out.push((version.clone(), flavor.clone(), licence.clone(), install.clone(), product.clone()));
                }
                licence.clear();
            }
            _ => {}
        }
        rest = after;
    }
    out
}

#[cfg(any(windows, test))]
fn unhex(s: &str) -> Vec<u8> {
    let s = s.trim();
    (0..s.len() / 2).filter_map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()).collect()
}

// ------------------------------------------------------------------ Windows Credential Manager

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedCredential {
    kind: u32,
    target: String,
    user: String,
    /// The secret, base64 (empty when Windows doesn't hand it out, as for domain passwords).
    secret: String,
    comment: String,
    alias: String,
    persist: u32,
}

/// Windows' own sign-in tokens for this device, which mean nothing on another PC.
#[cfg(any(windows, test))]
fn device_token(target: &str) -> bool {
    let t = target.to_ascii_lowercase();
    ["virtualapp/didlogical", "microsoftaccount:", "windowslive:", "xbl", "xboxlive", "sso_pop_device", "onedrive cached credential", "windows_hello"]
        .iter()
        .any(|p| t.starts_with(p))
}

/// Save this user's saved Windows credentials (Credential Manager): a file SafeHarbor puts back on
/// restore, and a readable list.
pub fn export_credentials(out_dir: &Path) -> std::result::Result<(), String> {
    #[cfg(windows)]
    {
        use base64::Engine;
        use windows_sys::Win32::Security::Credentials::{CredEnumerateW, CredFree, CREDENTIALW, CRED_TYPE_DOMAIN_PASSWORD, CRED_TYPE_GENERIC};
        let mut saved: Vec<SavedCredential> = Vec::new();
        unsafe {
            let mut count: u32 = 0;
            let mut list: *mut *mut CREDENTIALW = std::ptr::null_mut();
            if CredEnumerateW(std::ptr::null(), 0, &mut count, &mut list) != 0 {
                for i in 0..count as usize {
                    let c = &**list.add(i);
                    if c.Type != CRED_TYPE_GENERIC && c.Type != CRED_TYPE_DOMAIN_PASSWORD {
                        continue;
                    }
                    let target = from_wide_ptr(c.TargetName);
                    if device_token(&target) {
                        continue;
                    }
                    let secret = if c.CredentialBlobSize > 0 && !c.CredentialBlob.is_null() {
                        std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
                    } else {
                        Vec::new()
                    };
                    saved.push(SavedCredential {
                        kind: c.Type,
                        target,
                        user: from_wide_ptr(c.UserName),
                        secret: base64::engine::general_purpose::STANDARD.encode(&secret),
                        comment: from_wide_ptr(c.Comment),
                        alias: from_wide_ptr(c.TargetAlias),
                        persist: c.Persist,
                    });
                }
                CredFree(list as *const core::ffi::c_void);
            }
        }
        if saved.is_empty() {
            std::fs::write(out_dir.join("README.txt"), "No saved Windows credentials were found for this user.\r\n").map_err(|e| e.to_string())?;
            return Ok(());
        }
        let mut readable = String::from("Saved Windows credentials (Credential Manager)\r\nSafeHarbor puts these back automatically when it restores this backup for the signed-in user.\r\n\r\n");
        for c in &saved {
            let secret = base64::engine::general_purpose::STANDARD.decode(&c.secret).unwrap_or_default();
            let shown = if secret.is_empty() { "(Windows keeps this password hidden: type it again on the new PC)".to_string() } else { secret_text(&secret).unwrap_or_else(|| "(not text)".into()) };
            readable.push_str(&format!("{}\r\n  User: {}\r\n  Password: {}\r\n\r\n", c.target, c.user, shown));
        }
        std::fs::write(out_dir.join("credentials.txt"), readable).map_err(|e| e.to_string())?;
        std::fs::write(out_dir.join("credentials.json"), serde_json::to_string_pretty(&saved).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = out_dir;
        Ok(())
    }
}

/// A secret as text, when it is UTF-16 text (how Windows apps usually store passwords).
#[cfg(any(windows, test))]
fn secret_text(secret: &[u8]) -> Option<String> {
    if secret.len() % 2 != 0 {
        return String::from_utf8(secret.to_vec()).ok().filter(|s| !s.chars().any(|c| c.is_control()));
    }
    let wide: Vec<u16> = secret.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let text = String::from_utf16(&wide).ok()?;
    let text = text.trim_end_matches('\0').to_string();
    if text.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(text)
}

/// Put saved credentials back into this user's Credential Manager, then delete the restored files
/// (they hold passwords in plain text). Returns a line for the log.
pub fn import_credentials(dir: &Path) -> std::result::Result<String, String> {
    let file = dir.join("credentials.json");
    if !file.is_file() {
        return Ok("Saved Windows credentials: none in the backup".into());
    }
    let text = std::fs::read_to_string(&file).map_err(|e| format!("Saved Windows credentials: {e}"))?;
    let saved: Vec<SavedCredential> = serde_json::from_str(&text).map_err(|e| format!("Saved Windows credentials: {e}"))?;
    #[cfg(windows)]
    let (added, retype) = {
        use base64::Engine;
        use windows_sys::Win32::Security::Credentials::{CredWriteW, CREDENTIALW, CRED_PERSIST_ENTERPRISE, CRED_PERSIST_LOCAL_MACHINE};
        let mut added = 0usize;
        let mut retype: Vec<String> = Vec::new();
        for c in &saved {
            let mut secret = base64::engine::general_purpose::STANDARD.decode(&c.secret).unwrap_or_default();
            if secret.is_empty() {
                retype.push(format!("{} ({})", c.target, c.user));
                continue;
            }
            let (mut target, mut user, mut comment, mut alias) = (wide(&c.target), wide(&c.user), wide(&c.comment), wide(&c.alias));
            let cred = CREDENTIALW {
                Type: c.kind,
                TargetName: target.as_mut_ptr(),
                Comment: if c.comment.is_empty() { std::ptr::null_mut() } else { comment.as_mut_ptr() },
                CredentialBlobSize: secret.len() as u32,
                CredentialBlob: secret.as_mut_ptr(),
                Persist: if c.persist == CRED_PERSIST_ENTERPRISE { CRED_PERSIST_ENTERPRISE } else { CRED_PERSIST_LOCAL_MACHINE },
                TargetAlias: if c.alias.is_empty() { std::ptr::null_mut() } else { alias.as_mut_ptr() },
                UserName: if c.user.is_empty() { std::ptr::null_mut() } else { user.as_mut_ptr() },
                ..Default::default()
            };
            if unsafe { CredWriteW(&cred, 0) } != 0 {
                added += 1;
            } else {
                retype.push(format!("{} ({})", c.target, c.user));
            }
        }
        (added, retype)
    };
    #[cfg(not(windows))]
    let (added, retype): (usize, Vec<String>) = (0, saved.iter().map(|c| c.target.clone()).collect());
    // The restored copies hold passwords in plain text: remove them now they're in Windows.
    let _ = std::fs::remove_file(&file);
    let _ = std::fs::remove_file(dir.join("credentials.txt"));
    let mut note = format!("{added} saved Windows credential(s) were put back into Credential Manager by SafeHarbor.\r\n");
    if !retype.is_empty() {
        note.push_str("\r\nThese need their password typed again (Windows doesn't hand them out):\r\n");
        for t in &retype {
            note.push_str(&format!("  {t}\r\n"));
        }
    }
    let _ = std::fs::write(dir.join("README.txt"), note);
    if retype.is_empty() {
        Ok(format!("Saved Windows credentials: put back {added}"))
    } else {
        Err(format!("Saved Windows credentials: put back {added}; {} need their password typed again (listed in \"{}\")", retype.len(), dir.join("README.txt").display()))
    }
}

#[cfg(windows)]
unsafe fn from_wide_ptr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    while *p.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}

// ------------------------------------------------------------------ Email account passwords

/// Save this user's email account passwords: Outlook POP/IMAP accounts (from its settings) and
/// Thunderbird / PostBox (from their profiles). One CSV per program.
pub fn export_mail_passwords(out_dir: &Path) -> std::result::Result<(), String> {
    let mut wrote = 0usize;
    let mut notes = String::new();
    #[cfg(windows)]
    {
        let rows = outlook_accounts();
        if !rows.is_empty() {
            let mut w = String::from("account,email,server,username,password\n");
            for (account, email, server, user, pw) in &rows {
                w.push_str(&format!("{},{},{},{},{}\n", csv_field(account), csv_field(email), csv_field(server), csv_field(user), csv_field(pw)));
            }
            std::fs::write(out_dir.join("Outlook_accounts.csv"), w).map_err(|e| e.to_string())?;
            wrote += 1;
        }
    }
    let appdata = std::env::var("APPDATA").unwrap_or_default();
    for (label, rel) in [("Thunderbird", r"Thunderbird\Profiles"), ("PostBox", r"Postbox\Profiles")] {
        mozilla_export(label, &Path::new(&appdata).join(rel), out_dir, &mut wrote, &mut notes);
    }
    if !notes.is_empty() {
        let _ = std::fs::write(out_dir.join("NOT-EXPORTED.txt"), notes);
    }
    if wrote == 0 {
        std::fs::write(
            out_dir.join("README.txt"),
            "No email passwords were exported. Microsoft 365, Outlook.com and Exchange accounts sign in with the account itself, and newer Outlook keeps POP/IMAP passwords in Windows Credential Manager (see \"Saved Windows credentials\").\r\n",
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Each Mozilla-style profile under `profiles_dir` → `<label>_<profile>.csv` (url,username,password).
fn mozilla_export(label: &str, profiles_dir: &Path, out_dir: &Path, wrote: &mut usize, notes: &mut String) {
    let Ok(rd) = std::fs::read_dir(profiles_dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        let profile = e.file_name().to_string_lossy().to_string();
        match crate::mozilla::read_profile(&p) {
            Ok(logins) if !logins.is_empty() => {
                let mut w = String::from("url,username,password\n");
                for l in &logins {
                    w.push_str(&format!("{},{},{}\n", csv_field(&l.url), csv_field(&l.user), csv_field(&l.password)));
                }
                let name = format!("{label}_{profile}.csv").replace([' ', '\\', '/'], "_");
                if std::fs::write(out_dir.join(name), w).is_ok() {
                    *wrote += 1;
                }
            }
            Ok(_) => {}
            Err(e) => notes.push_str(&format!("{label} profile \"{profile}\": {e}\r\n")),
        }
    }
}

/// Outlook POP/IMAP accounts: (account, email, server, user name, password).
#[cfg(windows)]
fn outlook_accounts() -> Vec<(String, String, String, String, String)> {
    let script = r#"
$roots = @('HKCU:\Software\Microsoft\Office\16.0\Outlook\Profiles', 'HKCU:\Software\Microsoft\Office\15.0\Outlook\Profiles',
           'HKCU:\Software\Microsoft\Windows NT\CurrentVersion\Windows Messaging Subsystem\Profiles')
foreach ($r in $roots) {
  Get-ChildItem "$r\*\9375CFF0413111d3B88A00104B2A6676\*" -ErrorAction SilentlyContinue | ForEach-Object {
    $p = Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue
    $o = @{}
    foreach ($n in $p.PSObject.Properties.Name) {
      if ($n -match '^(Account Name|Email|Display Name|(IMAP|POP3|SMTP|HTTP) (Server|User|Password))$') {
        $v = $p.$n
        if ($v -is [byte[]]) { $o[$n] = 'hex:' + (($v | ForEach-Object { $_.ToString('x2') }) -join '') } else { $o[$n] = [string]$v }
      }
    }
    if ($o.Count -gt 0) { $o | ConvertTo-Json -Compress }
  }
}
"#;
    let text = crate::system::run_powershell(script).unwrap_or_default();
    let mut out = Vec::new();
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else { continue };
        let get = |k: &str| v.get(k).and_then(|x| x.as_str()).map(outlook_text).unwrap_or_default();
        let pick = |kind: &str| ["IMAP", "POP3", "HTTP", "SMTP"].iter().map(|p| get(&format!("{p} {kind}"))).find(|s| !s.is_empty()).unwrap_or_default();
        let password = ["IMAP", "POP3", "HTTP", "SMTP"]
            .iter()
            .filter_map(|p| v.get(format!("{p} Password")).and_then(|x| x.as_str()))
            .find_map(outlook_password)
            .unwrap_or_default();
        let (server, user) = (pick("Server"), pick("User"));
        if server.is_empty() && user.is_empty() {
            continue;
        }
        out.push((get("Account Name"), get("Email"), server, user, password));
    }
    out
}

/// An Outlook setting value: text, or `hex:` UTF-16 bytes.
#[cfg(any(windows, test))]
fn outlook_text(v: &str) -> String {
    match v.strip_prefix("hex:") {
        Some(h) => secret_text(&unhex(h)).unwrap_or_default(),
        None => v.to_string(),
    }
}

/// An Outlook password value: `hex:` + one marker byte + a DPAPI blob of UTF-16 text.
#[cfg(windows)]
fn outlook_password(v: &str) -> Option<String> {
    let bytes = unhex(v.strip_prefix("hex:")?);
    let clear = dpapi_unprotect(bytes.get(1..)?)?;
    secret_text(&clear)
}

// ------------------------------------------------------------------ Settings secrets

/// Keep a secret in the settings file without writing it in plain text (Windows ties it to this
/// user account).
pub fn protect(secret: &str) -> String {
    use base64::Engine;
    if secret.is_empty() {
        return String::new();
    }
    #[cfg(windows)]
    {
        if let Some(blob) = dpapi_protect(secret.as_bytes()) {
            return format!("dpapi:{}", base64::engine::general_purpose::STANDARD.encode(blob));
        }
    }
    format!("b64:{}", base64::engine::general_purpose::STANDARD.encode(secret))
}

pub fn unprotect(stored: &str) -> String {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    if let Some(rest) = stored.strip_prefix("b64:") {
        return b64.decode(rest).ok().and_then(|v| String::from_utf8(v).ok()).unwrap_or_default();
    }
    #[cfg(windows)]
    {
        if let Some(rest) = stored.strip_prefix("dpapi:") {
            return b64.decode(rest).ok().and_then(|v| dpapi_unprotect(&v)).and_then(|v| String::from_utf8(v).ok()).unwrap_or_default();
        }
    }
    String::new()
}

#[cfg(windows)]
fn dpapi_protect(data: &[u8]) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        if CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut output) == 0 {
            return None;
        }
        let owned = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData as *mut core::ffi::c_void);
        Some(owned)
    }
}

#[cfg(test)]
mod tests {
    use super::decode_product_key;

    #[test]
    fn quickbooks_registration() {
        let xml = r#"<?xml version="1.0"?>
<QBREGISTRATION>
 <VERSION number="34.0">
  <FLAVOR name="pro">
   <InstallID>A1B2C3</InstallID>
   <LicenseNumber>1234-5678-9012-345</LicenseNumber>
   <ProductNum>123-456</ProductNum>
  </FLAVOR>
  <FLAVOR name="accountant"></FLAVOR>
 </VERSION>
</QBREGISTRATION>"#;
        let found = super::quickbooks_licences(xml);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0], ("34.0".into(), "pro".into(), "1234-5678-9012-345".into(), "A1B2C3".into(), "123-456".into()));
    }

    #[test]
    fn credential_helpers() {
        assert!(super::device_token("virtualapp/didlogical"));
        assert!(super::device_token("MicrosoftAccount:user=sam@example.com"));
        assert!(!super::device_token("Domain:target=nas01"));
        let utf16: Vec<u8> = "p@ss".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        assert_eq!(super::secret_text(&utf16).as_deref(), Some("p@ss"));
        assert_eq!(super::outlook_text("hex:730061000000"), "sa");
        assert_eq!(super::outlook_text("plain"), "plain");
        assert_eq!(super::unprotect(&super::protect("abc")), "abc");
        assert_eq!(super::unprotect(""), "");
    }

    #[test]
    fn office_2010_key_offset() {
        let mut blob = vec![0u8; 0x328 + 20];
        blob[0x328] = 1;
        let key = super::decode_key_at(&blob, 0x328).unwrap();
        assert_eq!(key.len(), 29);
        assert_ne!(key, "BBBBB-BBBBB-BBBBB-BBBBB-BBBBB");
    }

    #[test]
    fn windows_11_and_placeholder_keys() {
        assert_eq!(super::edition_name("Windows 10 Pro", "22631"), "Windows 11 Pro");
        assert_eq!(super::edition_name("Windows 10 Pro", "19045"), "Windows 10 Pro");
        assert!(super::generic_key("VK7JG-NPHTM-C97JM-9MPGT-3V66T"));
        assert!(!super::generic_key("ABCDE-FGHJK-MNPQR-TVWXY-23467"));
    }

    /// A blob whose key bytes are all zero decodes to all "B" (the first base-24 symbol).
    #[test]
    fn product_key_shape() {
        let blob = vec![0u8; 80];
        let key = decode_product_key(&blob).unwrap();
        assert_eq!(key, "BBBBB-BBBBB-BBBBB-BBBBB-BBBBB");
        assert!(super::blank_key(&key));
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
