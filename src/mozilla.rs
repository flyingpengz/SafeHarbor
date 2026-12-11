//! Saved logins of Mozilla-family programs (Firefox, Waterfox, LibreWolf, SeaMonkey, Thunderbird,
//! PostBox), read from the profile's own key store (`key4.db`) and `logins.json`.
//!
//! Only works when the profile has no Primary (master) password, which is the usual case. The
//! profile's files aren't tied to Windows, so copying the profile folder already carries the
//! logins over; this export is for importing them into another browser, or for the record.

use std::path::Path;

pub struct Login {
    pub url: String,
    pub user: String,
    pub password: String,
}

/// The CKA_ID of the key that encrypts the logins.
const KEY_ID: [u8; 16] = [0xf8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

const OID_PBE_SHA1_3DES: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x05, 0x01, 0x03];
const OID_PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0d];
const OID_DES_EDE3_CBC: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x03, 0x07];
const OID_AES256_CBC: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2a];

/// Read every saved login of one profile folder.
pub fn read_profile(profile: &Path) -> Result<Vec<Login>, String> {
    let logins_file = profile.join("logins.json");
    if !logins_file.is_file() {
        return Ok(Vec::new());
    }
    let key4 = profile.join("key4.db");
    if !key4.is_file() {
        return Err("this profile uses an old key store (key3.db) that SafeHarbor can't read".into());
    }
    // The program keeps the database open while it runs: read a copy.
    let tmp = std::env::temp_dir().join(format!("SafeHarbor-key4-{}.db", std::process::id()));
    std::fs::copy(&key4, &tmp).map_err(|e| e.to_string())?;
    let key = read_key(&tmp);
    let _ = std::fs::remove_file(&tmp);
    let key = key?;
    let text = std::fs::read_to_string(&logins_file).map_err(|e| e.to_string())?;
    decrypt_logins(&text, &key)
}

/// The key that encrypts the logins, from `key4.db` (fails when a Primary Password is set).
fn read_key(db: &Path) -> Result<Vec<u8>, String> {
    let conn = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
    let (global_salt, check): (Vec<u8>, Vec<u8>) = conn
        .query_row("SELECT item1, item2 FROM metadata WHERE id = 'password'", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| format!("unreadable key store ({e})"))?;
    let clear = decrypt_pbe(&check, &global_salt).ok_or("unreadable key store")?;
    if !clear.starts_with(b"password-check") {
        return Err("the profile is protected by a Primary Password".into());
    }
    let mut stmt = conn.prepare("SELECT a11, a102 FROM nssPrivate").map_err(|e| e.to_string())?;
    let rows: Vec<(Vec<u8>, Vec<u8>)> = stmt
        .query_map([], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Option<Vec<u8>>>(1)?.unwrap_or_default())))
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();
    let row = rows.iter().find(|(_, id)| id.as_slice() == KEY_ID).or_else(|| rows.first()).ok_or("no key in the key store")?;
    let key = decrypt_pbe(&row.0, &global_salt).ok_or("couldn't decrypt the key store")?;
    Ok(key)
}

/// Decrypt the `logins.json` text with the profile key.
pub fn decrypt_logins(json_text: &str, key: &[u8]) -> Result<Vec<Login>, String> {
    use base64::Engine;
    let json: serde_json::Value = serde_json::from_str(json_text).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let Some(list) = json.get("logins").and_then(|l| l.as_array()) else { return Ok(out) };
    for l in list {
        let url = l.get("hostname").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let field = |name: &str| -> Option<String> {
            let b64 = l.get(name)?.as_str()?;
            let der = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
            let clear = decrypt_login_field(&der, key)?;
            String::from_utf8(clear).ok()
        };
        let (Some(user), Some(password)) = (field("encryptedUsername"), field("encryptedPassword")) else { continue };
        out.push(Login { url, user, password });
    }
    Ok(out)
}

/// `SEQUENCE { OCTET STRING keyId, SEQUENCE { OID cipher, OCTET STRING iv }, OCTET STRING data }`
fn decrypt_login_field(der_bytes: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    let (tag, body, _) = der(der_bytes)?;
    if tag != 0x30 {
        return None;
    }
    let (_, _key_id, rest) = der(body)?;
    let (_, alg, rest) = der(rest)?;
    let (_, data, _) = der(rest)?;
    let (_, oid, alg_rest) = der(alg)?;
    let (_, iv, _) = der(alg_rest)?;
    let clear = if oid == OID_DES_EDE3_CBC {
        tdes_cbc(key.get(..24)?, iv, data)?
    } else if oid == OID_AES256_CBC {
        aes256_cbc(key.get(..32)?, iv, data)?
    } else {
        return None;
    };
    unpad(clear)
}

/// Decrypt a password-based-encryption blob from `key4.db` (empty Primary Password).
/// Returns the raw decrypted bytes, padding removed when it's valid.
fn decrypt_pbe(der_bytes: &[u8], global_salt: &[u8]) -> Option<Vec<u8>> {
    use sha1::{Digest, Sha1};
    let (tag, body, _) = der(der_bytes)?;
    if tag != 0x30 {
        return None;
    }
    let (_, alg, rest) = der(body)?;
    let (_, data, _) = der(rest)?;
    let (_, oid, params) = der(alg)?;
    let (_, params, _) = der(params)?;
    if oid == OID_PBE_SHA1_3DES {
        // SEQUENCE { OCTET STRING entrySalt, INTEGER iterations }
        let (_, entry_salt, _) = der(params)?;
        let hp = Sha1::digest(global_salt).to_vec(); // SHA1(globalSalt + empty password)
        let mut pes = entry_salt.to_vec();
        pes.resize(20.max(entry_salt.len()), 0);
        let chp = Sha1::digest([hp.as_slice(), entry_salt].concat()).to_vec();
        let k1 = hmac_sha1(&chp, &[pes.as_slice(), entry_salt].concat());
        let tk = hmac_sha1(&chp, &pes);
        let k2 = hmac_sha1(&chp, &[tk.as_slice(), entry_salt].concat());
        let k = [k1, k2].concat();
        let iv = &k[k.len() - 8..];
        let clear = tdes_cbc(&k[..24], iv, data)?;
        Some(unpad(clear.clone()).unwrap_or(clear))
    } else if oid == OID_PBES2 {
        // SEQUENCE { SEQUENCE { OID pbkdf2, SEQUENCE { salt, iterations, keyLength?, prf } },
        //            SEQUENCE { OID aes256-cbc, OCTET STRING iv } }
        let (_, kdf, rest) = der(params)?;
        let (_, enc, _) = der(rest)?;
        let (_, _kdf_oid, kdf_rest) = der(kdf)?;
        let (_, kdf_params, _) = der(kdf_rest)?;
        let (_, salt, rest) = der(kdf_params)?;
        let (_, iter_bytes, rest) = der(rest)?;
        let iterations = be_uint(iter_bytes)? as u32;
        let key_len = match der(rest) {
            Some((0x02, len_bytes, _)) => be_uint(len_bytes)? as usize,
            _ => 32,
        };
        let (_, _enc_oid, enc_rest) = der(enc)?;
        let (_, iv_part, _) = der(enc_rest)?;
        let password = Sha1::digest(global_salt).to_vec();
        let mut key = vec![0u8; key_len];
        pbkdf2::pbkdf2_hmac::<sha2::Sha256>(&password, salt, iterations, &mut key);
        // NSS stores the 16-byte IV as an OCTET STRING missing its own header (04 0E).
        let iv: Vec<u8> = if iv_part.len() == 16 { iv_part.to_vec() } else { [&[0x04, 0x0e][..], iv_part].concat() };
        let clear = aes256_cbc(key.get(..32)?, &iv, data)?;
        Some(unpad(clear.clone()).unwrap_or(clear))
    } else {
        None
    }
}

fn hmac_sha1(key: &[u8], data: &[u8]) -> Vec<u8> {
    use hmac::{Hmac, Mac};
    let mut mac = <Hmac<sha1::Sha1> as Mac>::new_from_slice(key).expect("any key length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn tdes_cbc(key: &[u8], iv: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    use cbc::cipher::{block_padding::NoPadding, BlockDecryptMut, KeyIvInit};
    if iv.len() != 8 || data.is_empty() || data.len() % 8 != 0 {
        return None;
    }
    let dec = cbc::Decryptor::<des::TdesEde3>::new_from_slices(key, iv).ok()?;
    let mut buf = data.to_vec();
    dec.decrypt_padded_mut::<NoPadding>(&mut buf).ok()?;
    Some(buf)
}

fn aes256_cbc(key: &[u8], iv: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    use cbc::cipher::{block_padding::NoPadding, BlockDecryptMut, KeyIvInit};
    if iv.len() != 16 || data.is_empty() || data.len() % 16 != 0 {
        return None;
    }
    let dec = cbc::Decryptor::<aes::Aes256>::new_from_slices(key, iv).ok()?;
    let mut buf = data.to_vec();
    dec.decrypt_padded_mut::<NoPadding>(&mut buf).ok()?;
    Some(buf)
}

/// Remove PKCS#7 padding (None when the padding isn't valid).
fn unpad(mut v: Vec<u8>) -> Option<Vec<u8>> {
    let n = *v.last()? as usize;
    if n == 0 || n > 16 || n > v.len() || !v[v.len() - n..].iter().all(|b| *b as usize == n) {
        return None;
    }
    v.truncate(v.len() - n);
    Some(v)
}

fn be_uint(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    Some(bytes.iter().fold(0u64, |acc, b| (acc << 8) | *b as u64))
}

/// One DER element: (tag, contents, the bytes after it).
fn der(input: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *input.first()?;
    let first = *input.get(1)? as usize;
    let (len, start) = if first < 0x80 {
        (first, 2)
    } else {
        let n = first & 0x7f;
        if n == 0 || n > 4 {
            return None;
        }
        let len = input.get(2..2 + n)?.iter().fold(0usize, |acc, b| (acc << 8) | *b as usize);
        (len, 2 + n)
    };
    let end = start.checked_add(len)?;
    Some((tag, input.get(start..end)?, input.get(end..)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut v = vec![tag];
        if body.len() < 0x80 {
            v.push(body.len() as u8);
        } else {
            v.push(0x82);
            v.extend_from_slice(&(body.len() as u16).to_be_bytes());
        }
        v.extend_from_slice(body);
        v
    }

    fn aes_encrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Vec<u8> {
        use cbc::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
        let enc = cbc::Encryptor::<aes::Aes256>::new_from_slices(key, iv).unwrap();
        let mut buf = data.to_vec();
        buf.resize(data.len() + 16, 0);
        let n = enc.encrypt_padded_mut::<Pkcs7>(&mut buf, data.len()).unwrap().len();
        buf.truncate(n);
        buf
    }

    fn tdes_encrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Vec<u8> {
        use cbc::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
        let enc = cbc::Encryptor::<des::TdesEde3>::new_from_slices(key, iv).unwrap();
        let mut buf = data.to_vec();
        buf.resize(data.len() + 16, 0);
        let n = enc.encrypt_padded_mut::<Pkcs7>(&mut buf, data.len()).unwrap().len();
        buf.truncate(n);
        buf
    }

    /// Build a PBES2 blob the way NSS writes it (PBKDF2-SHA256 + AES-256-CBC, IV missing its header).
    fn pbes2_blob(global_salt: &[u8], clear: &[u8]) -> Vec<u8> {
        use sha1::{Digest, Sha1};
        let salt = [7u8; 32];
        let iter = 1000u32;
        let iv14 = [9u8; 14];
        let mut key = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<sha2::Sha256>(&Sha1::digest(global_salt), &salt, iter, &mut key);
        let iv = [&[0x04, 0x0e][..], &iv14[..]].concat();
        let ct = aes_encrypt(&key, &iv, clear);
        let hmac_sha256 = tlv(0x30, &[tlv(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x09]), tlv(0x05, &[])].concat());
        let kdf_params = tlv(0x30, &[tlv(0x04, &salt), tlv(0x02, &[0x03, 0xe8]), tlv(0x02, &[0x20]), hmac_sha256].concat());
        let kdf = tlv(0x30, &[tlv(0x06, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0c]), kdf_params].concat());
        let enc = tlv(0x30, &[tlv(0x06, OID_AES256_CBC), tlv(0x04, &iv14)].concat());
        let alg = tlv(0x30, &[tlv(0x06, OID_PBES2), tlv(0x30, &[kdf, enc].concat())].concat());
        tlv(0x30, &[alg, tlv(0x04, &ct)].concat())
    }

    #[test]
    fn pbes2_key_store_and_aes_logins() {
        use base64::Engine;
        let salt = b"global-salt-1234";
        let check = decrypt_pbe(&pbes2_blob(salt, b"password-check\x02\x02"), salt).unwrap();
        assert!(check.starts_with(b"password-check"));
        let login_key = [5u8; 32];
        assert_eq!(decrypt_pbe(&pbes2_blob(salt, &login_key), salt).unwrap(), login_key.to_vec());

        let field = |text: &str| {
            let iv = [3u8; 16];
            let ct = aes_encrypt(&login_key, &iv, text.as_bytes());
            let der = tlv(0x30, &[tlv(0x04, &KEY_ID), tlv(0x30, &[tlv(0x06, OID_AES256_CBC), tlv(0x04, &iv)].concat()), tlv(0x04, &ct)].concat());
            base64::engine::general_purpose::STANDARD.encode(der)
        };
        let json = format!(
            r#"{{"logins":[{{"hostname":"https://example.com","encryptedUsername":"{}","encryptedPassword":"{}"}}]}}"#,
            field("sam@example.com"),
            field("p@ss, \"word\"")
        );
        let logins = decrypt_logins(&json, &login_key).unwrap();
        assert_eq!(logins.len(), 1);
        assert_eq!(logins[0].url, "https://example.com");
        assert_eq!(logins[0].user, "sam@example.com");
        assert_eq!(logins[0].password, "p@ss, \"word\"");
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    /// Vectors made separately with Python (hashlib + cryptography), following firefox_decrypt.
    #[test]
    fn independent_vectors() {
        let tdes = unhex("30383024060b2a864886f70d010c05010330150410656e74727973616c742d78797a2d313202010104103f8b1eb1044735fb8c2b4964f17ce90e");
        assert_eq!(decrypt_pbe(&tdes, b"globalsalt-abc").unwrap(), b"password-check");
        let pbes2 = unhex("308184307006092a864886f70d01050d3063304406092a864886f70d01050c30370420000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f02022710020120300c06082a864886f70d02090500301b060960864801650304012a040e6465666768696a6b6c6d6e6f707104101e2c2f407ef078a2d5c259a31e5651cf");
        assert_eq!(decrypt_pbe(&pbes2, b"gsalt-pbes2").unwrap(), b"password-check");
        // A wrong salt (as with a Primary Password) doesn't give the check text.
        assert!(!decrypt_pbe(&pbes2, b"other").map(|v| v.starts_with(b"password-check")).unwrap_or(false));
    }

    /// A whole profile folder: key4.db (SQLite) + logins.json.
    #[test]
    fn reads_a_profile_folder() {
        use base64::Engine;
        let dir = std::env::temp_dir().join(format!("sh_moz_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let salt = b"salt-for-profile";
        let login_key = [0x42u8; 32];
        {
            let db = rusqlite::Connection::open(dir.join("key4.db")).unwrap();
            db.execute_batch("CREATE TABLE metadata (id PRIMARY KEY UNIQUE ON CONFLICT REPLACE, item1, item2); CREATE TABLE nssPrivate (id PRIMARY KEY UNIQUE ON CONFLICT ABORT, a11, a102);").unwrap();
            db.execute("INSERT INTO metadata VALUES ('password', ?1, ?2)", rusqlite::params![salt.to_vec(), pbes2_blob(salt, b"password-check\x02\x02")]).unwrap();
            db.execute("INSERT INTO nssPrivate VALUES (1, ?1, ?2)", rusqlite::params![pbes2_blob(salt, &login_key), KEY_ID.to_vec()]).unwrap();
        }
        let iv = [1u8; 16];
        let enc = |t: &str| {
            let der = tlv(0x30, &[tlv(0x04, &KEY_ID), tlv(0x30, &[tlv(0x06, OID_AES256_CBC), tlv(0x04, &iv)].concat()), tlv(0x04, &aes_encrypt(&login_key, &iv, t.as_bytes()))].concat());
            base64::engine::general_purpose::STANDARD.encode(der)
        };
        std::fs::write(
            dir.join("logins.json"),
            format!(r#"{{"nextId":2,"logins":[{{"id":1,"hostname":"https://shop.example","encryptedUsername":"{}","encryptedPassword":"{}"}}]}}"#, enc("me"), enc("secret")),
        )
        .unwrap();
        let logins = read_profile(&dir).unwrap();
        assert_eq!(logins.len(), 1);
        assert_eq!((logins[0].user.as_str(), logins[0].password.as_str()), ("me", "secret"));
        // A Primary Password: the check doesn't decrypt, and nothing is exported.
        {
            let db = rusqlite::Connection::open(dir.join("key4.db")).unwrap();
            db.execute("UPDATE metadata SET item2 = ?1 WHERE id = 'password'", rusqlite::params![pbes2_blob(b"another salt", b"password-check\x02\x02")]).unwrap();
        }
        assert!(read_profile(&dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn older_3des_logins() {
        use base64::Engine;
        let key = [0x11u8; 24];
        let iv = [0x22u8; 8];
        let ct = tdes_encrypt(&key, &iv, b"hunter2");
        let der = tlv(0x30, &[tlv(0x04, &KEY_ID), tlv(0x30, &[tlv(0x06, OID_DES_EDE3_CBC), tlv(0x04, &iv)].concat()), tlv(0x04, &ct)].concat());
        let b64 = base64::engine::general_purpose::STANDARD.encode(der);
        let json = format!(r#"{{"logins":[{{"hostname":"imap://mail.example.com","encryptedUsername":"{b64}","encryptedPassword":"{b64}"}}]}}"#);
        let logins = decrypt_logins(&json, &key).unwrap();
        assert_eq!(logins[0].password, "hunter2");
    }
}
