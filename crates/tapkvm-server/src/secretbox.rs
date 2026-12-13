//! Secrets at rest in the database (D135): authenticator (TOTP) secrets are
//! stored encrypted with AES-256-GCM under a key bound to this device.
//!
//! * **The key:** 32 random bytes, hex, in `<data_dir>/secrets.key` (mode
//!   0600, owned by the data folder's owner, i.e. the `tapkvm` user). Made on
//!   first start. It is never in the database, so a copy of the database file
//!   alone (a database snapshot, a stray copy, a diagnostics upload) doesn't
//!   reveal the secrets.
//! * **Backups** carry the key with the database inside the encrypted
//!   `.tapkvmbak` (D107), so a restore on new hardware keeps working.
//! * **Lost key:** the encrypted secrets can't be read; affected people sign in
//!   with a recovery code, or an administrator turns their authenticator off
//!   (`sudo tapkvm-server admin totp reset NAME`) and they enrol again.
//! * **Format:** `enc1:` + hex(12-byte random nonce ‖ ciphertext+tag); the
//!   user id is the associated data, so a secret can't be moved to another
//!   account. Values without the prefix are older plain secrets: read as they
//!   are, and encrypted at the next start ([`crate::db::Db::encrypt_plain_secrets`]).

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use anyhow::{Context, Result, anyhow};
use std::path::Path;
use std::sync::OnceLock;

pub const KEY_FILE: &str = "secrets.key";
const PREFIX: &str = "enc1:";

static KEY: OnceLock<[u8; 32]> = OnceLock::new();

static INIT: std::sync::Once = std::sync::Once::new();

/// Load (or make) the key in `data_dir`, sealed by the TPM when there is one
/// (D135, [`crate::hwtrust`]). Idempotent; the first folder wins. A TPM
/// mismatch is not an error here: the key stays locked and every use of it
/// says why ([`crate::hwtrust::key_problem`]).
pub fn init(data_dir: &Path) -> Result<()> {
    let mut r = Ok(());
    INIT.call_once(|| match crate::hwtrust::load_here(data_dir) {
        Ok(Some(k)) => {
            let _ = KEY.set(k);
        }
        Ok(None) => {}
        Err(e) => r = Err(e),
    });
    r
}

#[cfg(test)]
fn load_or_create(path: &Path) -> Result<[u8; 32]> {
    match std::fs::read_to_string(path) {
        Ok(t) => parse(&t).with_context(|| format!("{} is damaged", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut k = [0u8; 32];
            rand::fill(&mut k);
            write_private(path, &hex::encode(k))?;
            Ok(k)
        }
        Err(e) => Err(anyhow!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
fn parse(t: &str) -> Result<[u8; 32]> {
    let v = hex::decode(t.trim())?;
    v.try_into().map_err(|_| anyhow!("not 32 bytes"))
}

/// [`write_private`] over an existing file: a new file, then renamed.
pub(crate) fn write_private_replace(path: &Path, text: &str) -> Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    write_private(&tmp, text)?;
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(())
}

/// Mode 0600, and owned like its folder (a root-run admin command must not
/// leave a key the server can't read).
fn write_private(path: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    o.mode(0o600);
    let mut f = o.open(path).with_context(|| format!("creating {}", path.display()))?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    #[cfg(unix)]
    if let Some(dir) = path.parent()
        && let Ok(m) = std::fs::metadata(dir)
    {
        let _ = std::os::unix::fs::chown(path, Some(m.uid()), Some(m.gid()));
    }
    Ok(())
}

fn cipher() -> Result<Aes256Gcm> {
    #[cfg(test)]
    let k = KEY.get_or_init(|| [7u8; 32]);
    #[cfg(not(test))]
    let k = KEY.get().ok_or_else(|| match crate::hwtrust::key_problem() {
        Some(p) => anyhow!("the device key is locked. {p}"),
        None => anyhow!("the device key is not loaded"),
    })?;
    Ok(Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(k)))
}

#[cfg(test)]
fn is_sealed(v: &str) -> bool {
    v.starts_with(PREFIX)
}

/// Encrypt `plain` for user `uid`.
pub fn seal(uid: i64, plain: &str) -> Result<String> {
    let mut nonce = [0u8; 12];
    rand::fill(&mut nonce);
    let ct = cipher()?
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: plain.as_bytes(), aad: &uid.to_be_bytes() })
        .map_err(|_| anyhow!("encrypting a secret failed"))?;
    let mut out = nonce.to_vec();
    out.extend_from_slice(&ct);
    Ok(format!("{PREFIX}{}", hex::encode(out)))
}

/// Decrypt a stored value; plain (older) values come back as they are.
pub fn open(uid: i64, stored: &str) -> Result<String> {
    let Some(h) = stored.strip_prefix(PREFIX) else { return Ok(stored.to_string()) };
    let b = hex::decode(h).context("a stored secret is damaged")?;
    if b.len() < 12 + 16 {
        return Err(anyhow!("a stored secret is damaged"));
    }
    let (nonce, ct) = b.split_at(12);
    let p = cipher()?
        .decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad: &uid.to_be_bytes() })
        .map_err(|_| anyhow!("a stored secret can't be decrypted with this device's key (restored without its key?)"))?;
    String::from_utf8(p).context("a stored secret is damaged")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_round_trip_and_are_bound_to_their_account() {
        let s = seal(5, "JBSWY3DPEHPK3PXP").unwrap();
        assert!(is_sealed(&s) && !s.contains("JBSWY3DP"));
        assert_eq!(open(5, &s).unwrap(), "JBSWY3DPEHPK3PXP");
        assert!(open(6, &s).is_err(), "moved to another account: refused");
        assert_ne!(seal(5, "JBSWY3DPEHPK3PXP").unwrap(), s, "a fresh nonce each time");
        assert_eq!(open(5, "PLAINOLD").unwrap(), "PLAINOLD", "older plain values still read");
        let mut bad = s.clone();
        bad.pop();
        bad.push(if s.ends_with('0') { '1' } else { '0' });
        assert!(open(5, &bad).is_err(), "tampering is detected");
        assert!(open(5, "enc1:zz").is_err() && open(5, "enc1:00").is_err());
    }

    #[test]
    fn the_key_file_is_private_and_reused() {
        let d = crate::testtmp::dir("secretbox-key");
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join(KEY_FILE);
        let a = load_or_create(&p).unwrap();
        assert_eq!(load_or_create(&p).unwrap(), a);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::write(&p, "short").unwrap();
        assert!(load_or_create(&p).is_err(), "a damaged key is an error, never replaced silently");
        let _ = std::fs::remove_dir_all(&d);
    }
}
