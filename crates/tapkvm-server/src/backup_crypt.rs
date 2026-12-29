//! Encrypted backups (`.tapkvmbak`, DECISIONS.md D107, external audit BKP-5).
//!
//! A backup holds every secret on the device (password hashes, 2FA secrets,
//! the TLS key, Wi-Fi passwords) and often sits on a USB stick, so it is
//! encrypted with AES-256-GCM (RustCrypto `aes-gcm`: pure Rust, uses the CPU's
//! AES instructions when present and a constant-time software path otherwise;
//! nothing to install on any system).
//!
//! File layout:
//!
//! ```text
//! "TKVBAK01"                     8 bytes, magic
//! header length                  u32 big-endian
//! header                         JSON (`Header`): readable without a key, so
//!                                the backup list can show what each file is;
//!                                authenticated as part of every chunk
//! chunk*                         u32 big-endian length, then AES-256-GCM
//!                                ciphertext of up to 1 MiB of the tar.gz
//! ```
//!
//! Chunk nonce = the header's 7-byte random prefix, the chunk number (u32),
//! and a "last chunk" byte; so chunks can't be reordered, dropped, or the file
//! cut short without decryption failing.
//!
//! Each backup has its own random data key, stored in the header wrapped
//! (AES-256-GCM) by:
//! * the **device key** (`/etc/tapkvm/backup-device.key`, root-only): this device
//!   restores its own backups with no passphrase;
//! * the **recovery key** derived from the admin's recovery passphrase with
//!   Argon2id (`/etc/tapkvm/backup-recovery.json` keeps the derived key, not the
//!   passphrase, so scheduled backups can include it): a new SD card restores
//!   with the passphrase.
//!
//! Both files are in `/etc/tapkvm`, which every backup contains, so a restored
//! device can open its earlier backups as well.

#[cfg(unix)]
use aes_gcm::aead::{Aead, KeyInit, Payload};
#[cfg(unix)]
use aes_gcm::{Aes256Gcm, Key, Nonce};
#[cfg(unix)]
use anyhow::{Context, bail, ensure};
#[cfg(unix)]
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::path::Path;

#[cfg(unix)]
pub const MAGIC: &[u8; 8] = b"TKVBAK01";
#[cfg(unix)]
pub const EXT: &str = ".tapkvmbak";
#[cfg(unix)]
const CHUNK: usize = 1024 * 1024;
#[cfg(unix)]
const MAX_HEADER: u32 = 64 * 1024;
#[cfg(unix)]
const TAG: usize = 16;
#[cfg(unix)]
const WRAP_AAD: &[u8] = b"tapkvm-backup data key";

#[cfg(unix)]
pub const DEVICE_KEY_FILE: &str = "/etc/tapkvm/backup-device.key";
#[cfg(unix)]
pub const RECOVERY_FILE: &str = "/etc/tapkvm/backup-recovery.json";

#[cfg(unix)]
/// Where the key files are: `/etc/tapkvm` (a test folder in unit tests).
pub fn key_paths() -> (std::path::PathBuf, std::path::PathBuf) {
    #[cfg(test)]
    {
        let _ = (DEVICE_KEY_FILE, RECOVERY_FILE);
        let d = crate::testtmp::dir("backup-keys");
        (d.join("device.key"), d.join("recovery.json"))
    }
    #[cfg(not(test))]
    {
        (DEVICE_KEY_FILE.into(), RECOVERY_FILE.into())
    }
}

/// Argon2id settings for the recovery passphrase (OWASP's recommendation:
/// 19 MiB, 2 passes, 1 lane; fine on a 512 MB Pi Zero).
pub const KDF_M_KIB: u32 = 19 * 1024;
#[cfg(unix)]
pub const KDF_T: u32 = 2;
#[cfg(unix)]
pub const KDF_P: u32 = 1;
pub const MIN_PASSPHRASE: usize = 12;

/// The most a backup header may ask for (external audit BKP-5). The settings
/// come from the file, so a tampered header could otherwise make the root
/// helper allocate up to its own limit: 1 GiB used to be accepted, which
/// kills `tapkvm-netd` on a 512 MB Pi Zero or Pi 3. 64 MiB is over three
/// times our own 19 MiB and still fits beside the server on those boards; 4
/// passes and 4 lanes bound the time a header can cost.
pub const KDF_MAX_M_KIB: u32 = 64 * 1024;
#[cfg(unix)]
pub const KDF_MAX_T: u32 = 4;
#[cfg(unix)]
pub const KDF_MAX_P: u32 = 4;
// Room above our own setting, and small enough for a 512 MB board.
const _: () = assert!(KDF_MAX_M_KIB >= 3 * KDF_M_KIB && KDF_MAX_M_KIB <= 128 * 1024);

#[cfg(unix)]
/// Are these Argon2 settings (from a backup header) safe to run? Checked
/// before anything is allocated.
pub fn kdf_params_ok(m_kib: u32, t: u32, p: u32) -> anyhow::Result<()> {
    ensure!(
        (1..=KDF_MAX_P).contains(&p) && (1..=KDF_MAX_T).contains(&t) && (8 * p..=KDF_MAX_M_KIB).contains(&m_kib),
        "the backup's passphrase settings are out of range ({m_kib} KiB, {t} passes, {p} lanes, but the maximum is {KDF_MAX_M_KIB} KiB, {KDF_MAX_T}, {KDF_MAX_P}): the header is damaged or was changed"
    );
    Ok(())
}

#[cfg(unix)]
/// The readable part of a backup.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Header {
    pub format: u32,
    pub tapkvm_version: String,
    pub created: i64,
    pub host: String,
    pub board: String,
    pub target: String,
    pub os: String,
    /// `manual` or `scheduled` (only scheduled ones are deleted automatically).
    pub kind: String,
    pub cipher: String,
    pub nonce_prefix: String,
    pub keys: Vec<WrappedKey>,
}

#[cfg(unix)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum WrappedKey {
    Device { id: String, wrapped: String },
    Recovery { salt: String, m_kib: u32, t: u32, p: u32, wrapped: String },
}

#[cfg(unix)]
/// The recovery key as kept on the device (the derived key, never the passphrase).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Recovery {
    pub salt: String,
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
    pub key: String,
}

#[cfg(unix)]
/// The keys this device has for making and opening backups.
#[derive(Clone)]
pub struct Keys {
    pub device: [u8; 32],
    pub recovery: Option<Recovery>,
    /// Keys of other devices whose backups were restored here: they only open backups.
    pub older: Vec<[u8; 32]>,
}

#[cfg(unix)]
impl Keys {
    /// Every device key that can open a backup here, the own one first.
    pub fn opening(&self) -> impl Iterator<Item = &[u8; 32]> {
        std::iter::once(&self.device).chain(&self.older)
    }
}

#[cfg(unix)]
fn cipher(k: &[u8; 32]) -> Aes256Gcm {
    Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(k))
}

#[cfg(unix)]
/// The short id of a device key (shown in the list: "made on this device").
pub fn key_id(k: &[u8; 32]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(&Sha256::digest(k)[..4])
}

#[cfg(unix)]
/// Derive the recovery key from a passphrase.
pub fn derive(pass: &str, salt: &[u8], m_kib: u32, t: u32, p: u32) -> anyhow::Result<[u8; 32]> {
    use argon2::{Algorithm, Argon2, Params, Version};
    let params = Params::new(m_kib, t, p, Some(32)).map_err(|e| anyhow::anyhow!("argon2: {e}"))?;
    // The buffer only receives the derived key; Argon2 writes all 32 bytes.
    let mut out: [u8; 32] = rand::random();
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(pass.as_bytes(), salt, &mut out)
        .map_err(|e| anyhow::anyhow!("argon2: {e}"))?;
    Ok(out)
}

#[cfg(unix)]
/// A new recovery key from a passphrase (random salt).
pub fn new_recovery(pass: &str) -> anyhow::Result<Recovery> {
    ensure!(pass.chars().count() >= MIN_PASSPHRASE, "the recovery passphrase needs at least {MIN_PASSPHRASE} characters");
    ensure!(pass.len() <= 1024, "the recovery passphrase is too long");
    let salt: [u8; 16] = rand::random();
    let key = derive(pass, &salt, KDF_M_KIB, KDF_T, KDF_P)?;
    Ok(Recovery { salt: hex::encode(salt), m_kib: KDF_M_KIB, t: KDF_T, p: KDF_P, key: hex::encode(key) })
}

#[cfg(unix)]
fn wrap(kek: &[u8; 32], dek: &[u8; 32]) -> anyhow::Result<String> {
    let n: [u8; 12] = rand::random();
    let ct = cipher(kek).encrypt(Nonce::from_slice(&n), Payload { msg: dek, aad: WRAP_AAD }).map_err(|_| anyhow::anyhow!("wrap failed"))?;
    Ok(hex::encode([n.as_slice(), &ct].concat()))
}

#[cfg(unix)]
fn unwrap_key(kek: &[u8; 32], wrapped: &str) -> Option<[u8; 32]> {
    let b = hex::decode(wrapped).ok()?;
    if b.len() != 12 + 32 + TAG {
        return None;
    }
    let pt = cipher(kek).decrypt(Nonce::from_slice(&b[..12]), Payload { msg: &b[12..], aad: WRAP_AAD }).ok()?;
    pt.try_into().ok()
}

#[cfg(unix)]
fn hex32(s: &str) -> Option<[u8; 32]> {
    hex::decode(s).ok()?.try_into().ok()
}

#[cfg(unix)]
fn chunk_nonce(prefix: &[u8; 7], n: u32, last: bool) -> [u8; 12] {
    // The file's random prefix, the chunk number, and whether it is the last chunk.
    let c = n.to_be_bytes();
    let [p0, p1, p2, p3, p4, p5, p6] = *prefix;
    [p0, p1, p2, p3, p4, p5, p6, c[0], c[1], c[2], c[3], last as u8]
}

#[cfg(unix)]
/// Read as much as fits into `buf` (short only at the end of the input).
fn fill(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut got = 0;
    while got < buf.len() {
        match r.read(&mut buf[got..])? {
            0 => break,
            n => got += n,
        }
    }
    Ok(got)
}

#[cfg(unix)]
/// Encrypt `input` (a tar.gz) into `out`. `header` gets its keys and nonce here.
pub fn encrypt(mut header: Header, keys: &Keys, input: &mut impl Read, out: &mut impl Write) -> anyhow::Result<Header> {
    let dek: [u8; 32] = rand::random();
    let prefix: [u8; 7] = rand::random();
    header.format = 1;
    header.cipher = "AES-256-GCM".into();
    header.nonce_prefix = hex::encode(prefix);
    header.keys = vec![WrappedKey::Device { id: key_id(&keys.device), wrapped: wrap(&keys.device, &dek)? }];
    if let Some(r) = &keys.recovery {
        let kek = hex32(&r.key).context("the stored recovery key is damaged")?;
        header.keys.push(WrappedKey::Recovery { salt: r.salt.clone(), m_kib: r.m_kib, t: r.t, p: r.p, wrapped: wrap(&kek, &dek)? });
    }
    let hb = serde_json::to_vec(&header)?;
    out.write_all(MAGIC)?;
    out.write_all(&(hb.len() as u32).to_be_bytes())?;
    out.write_all(&hb)?;
    let c = cipher(&dek);
    // Read one chunk ahead, so the last one is known when it is sealed.
    let mut cur = vec![0u8; CHUNK];
    let mut next = vec![0u8; CHUNK];
    let mut cur_len = fill(input, &mut cur)?;
    let mut n: u32 = 0;
    loop {
        let next_len = if cur_len == CHUNK { fill(input, &mut next)? } else { 0 };
        let last = next_len == 0;
        let ct = c
            .encrypt(Nonce::from_slice(&chunk_nonce(&prefix, n, last)), Payload { msg: &cur[..cur_len], aad: &hb })
            .map_err(|_| anyhow::anyhow!("encryption failed"))?;
        out.write_all(&(ct.len() as u32).to_be_bytes())?;
        out.write_all(&ct)?;
        if last {
            break;
        }
        std::mem::swap(&mut cur, &mut next);
        cur_len = next_len;
        n = n.checked_add(1).context("backup too large")?;
    }
    out.flush()?;
    Ok(header)
}

#[cfg(unix)]
/// Read only the header (the backup list; no key needed). `None`: not an
/// encrypted backup.
pub fn read_header(r: &mut impl Read) -> anyhow::Result<Option<(Header, Vec<u8>)>> {
    let mut m = [0u8; 8];
    if fill(r, &mut m)? < 8 || &m != MAGIC {
        return Ok(None);
    }
    let mut l = [0u8; 4];
    r.read_exact(&mut l)?;
    let len = u32::from_be_bytes(l);
    ensure!(len <= MAX_HEADER, "backup header too large");
    let mut hb = vec![0u8; len as usize];
    r.read_exact(&mut hb)?;
    let h: Header = serde_json::from_slice(&hb).context("damaged backup header")?;
    ensure!(h.format == 1, "backup format {} is newer than this TapKVM understands", h.format);
    Ok(Some((h, hb)))
}

#[cfg(unix)]
/// Does the file start like an encrypted backup?
pub fn is_encrypted(path: &Path) -> bool {
    let mut m = [0u8; 8];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut m)).is_ok() && &m == MAGIC
}

#[cfg(unix)]
/// Find the data key: the device key first, then the recovery passphrase.
fn data_key(h: &Header, keys: Option<&Keys>, pass: Option<&str>) -> anyhow::Result<[u8; 32]> {
    if let Some(k) = keys {
        for w in &h.keys {
            if let WrappedKey::Device { wrapped, .. } = w
                && let Some(d) = k.opening().find_map(|key| unwrap_key(key, wrapped))
            {
                return Ok(d);
            }
        }
    }
    let has_recovery = h.keys.iter().any(|w| matches!(w, WrappedKey::Recovery { .. }));
    let Some(pass) = pass.filter(|p| !p.is_empty()) else {
        bail!(if has_recovery {
            "this backup was made on another device (or before a reinstall): enter its recovery passphrase"
        } else {
            "this backup was made on another device without a recovery passphrase, so only that device can open it"
        });
    };
    for w in &h.keys {
        if let WrappedKey::Recovery { salt, m_kib, t, p, wrapped } = w {
            // Refuse settings a tampered header could use to exhaust memory
            // or time, before the KDF allocates anything (BKP-5).
            kdf_params_ok(*m_kib, *t, *p)?;
            let salt = hex::decode(salt).ok().filter(|s| (8..=64).contains(&s.len())).context("damaged backup header (salt)")?;
            let kek = derive(pass, &salt, *m_kib, *t, *p)?;
            if let Some(d) = unwrap_key(&kek, wrapped) {
                return Ok(d);
            }
        }
    }
    bail!(if has_recovery { "wrong recovery passphrase" } else { "this backup has no recovery passphrase" })
}

#[cfg(unix)]
/// Decrypt a whole backup into `out` (the tar.gz). Nothing is trusted until
/// the last chunk checks out: callers write to a staging file and only use it
/// on `Ok`.
pub fn decrypt(input: &mut impl Read, out: &mut impl Write, keys: Option<&Keys>, pass: Option<&str>) -> anyhow::Result<Header> {
    let (h, hb) = read_header(input)?.context("not an encrypted TapKVM backup")?;
    let prefix: [u8; 7] = hex::decode(&h.nonce_prefix).ok().and_then(|v| v.try_into().ok()).context("damaged backup header")?;
    let dek = data_key(&h, keys, pass)?;
    let c = cipher(&dek);
    let mut n: u32 = 0;
    loop {
        let mut l = [0u8; 4];
        if fill(input, &mut l)? < 4 {
            bail!("the backup is cut short (the file is incomplete)");
        }
        let len = u32::from_be_bytes(l) as usize;
        ensure!((TAG..=CHUNK + TAG).contains(&len), "damaged backup");
        let mut ct = vec![0u8; len];
        input.read_exact(&mut ct).context("the backup is cut short (the file is incomplete)")?;
        // Try "not last" first; a chunk that only opens as "last" ends the file.
        let try_open = |last: bool| c.decrypt(Nonce::from_slice(&chunk_nonce(&prefix, n, last)), Payload { msg: &ct, aad: &hb });
        if let Ok(pt) = try_open(false) {
            out.write_all(&pt)?;
        } else if let Ok(pt) = try_open(true) {
            out.write_all(&pt)?;
            let mut extra = [0u8; 1];
            ensure!(fill(input, &mut extra)? == 0, "damaged backup: data after the end");
            out.flush()?;
            return Ok(h);
        } else {
            bail!("the backup is damaged or was changed (check failed at part {})", n + 1);
        }
        n = n.checked_add(1).context("damaged backup")?;
    }
}

// ------------------------------------------------------------ key files

#[cfg(unix)]
fn write_private(path: &Path, text: &str) -> anyhow::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("tmp");
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(unix)]
/// This device's keys, creating the device key on first use (root only).
pub fn load_keys(device_file: &Path, recovery_file: &Path) -> anyhow::Result<Keys> {
    let device = match std::fs::read_to_string(device_file) {
        Ok(t) => hex32(t.trim()).context("the backup device key is damaged")?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let k: [u8; 32] = rand::random();
            write_private(device_file, &format!("{}\n", hex::encode(k)))?;
            k
        }
        Err(e) => return Err(e.into()),
    };
    let recovery = match std::fs::read_to_string(recovery_file) {
        Ok(t) => Some(serde_json::from_str(&t).context("the backup recovery key is damaged")?),
        Err(_) => None,
    };
    Ok(Keys { device, recovery, older: older_keys(device_file) })
}

/// The keys in the file beside the device key, one on each line.
#[cfg(unix)]
fn older_keys(device_file: &Path) -> Vec<[u8; 32]> {
    let text = std::fs::read_to_string(device_file.with_extension("older")).unwrap_or_default();
    text.lines().filter_map(|l| hex32(l.trim())).collect()
}

/// After a restore: the device key at `mine` stays, and the keys of the backup
/// (at `theirs`, and the file beside it) are added to the older ones.
#[cfg(unix)]
pub fn keep_older(mine: &Path, theirs: &Path) -> anyhow::Result<()> {
    let device = |p: &Path| std::fs::read_to_string(p).ok().and_then(|t| hex32(t.trim()));
    let own = device(mine);
    let before = older_keys(mine);
    let mut all = before.clone();
    for k in device(theirs).into_iter().chain(older_keys(theirs)) {
        if Some(k) != own && !all.contains(&k) {
            all.push(k);
        }
    }
    if all.len() > before.len() {
        write_private(&mine.with_extension("older"), &all.iter().map(|k| format!("{}\n", hex::encode(k))).collect::<String>())?;
    }
    Ok(())
}

#[cfg(unix)]
/// Set (or with `None` remove) the recovery passphrase.
pub fn set_recovery(recovery_file: &Path, pass: Option<&str>) -> anyhow::Result<bool> {
    match pass {
        Some(p) => {
            let r = new_recovery(p)?;
            write_private(recovery_file, &serde_json::to_string(&r)?)?;
            Ok(true)
        }
        None => {
            let _ = std::fs::remove_file(recovery_file);
            Ok(false)
        }
    }
}

#[cfg(unix)]
/// Does this CPU have AES instructions? (Shown on the backup card; the
/// cipher picks them up by itself.)
pub fn aes_in_hardware() -> bool {
    let info = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    cpu_has_aes(&info)
}

#[cfg(unix)]
pub fn cpu_has_aes(cpuinfo: &str) -> bool {
    cpuinfo
        .lines()
        .filter(|l| l.starts_with("flags") || l.starts_with("Features") || l.starts_with("isa"))
        .any(|l| l.split(':').nth(1).is_some_and(|v| v.split_whitespace().any(|f| f == "aes")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The chunk nonce's layout is part of the file format: files written by
    /// earlier versions must still open. Random prefix, big-endian chunk
    /// number, then 1 for the last chunk and 0 for the others.
    #[cfg(unix)]
    #[test]
    fn chunk_nonce_layout_is_prefix_number_and_last_flag() {
        let prefix: [u8; 7] = rand::random();
        let v = chunk_nonce(&prefix, 0x0102_0304, true);
        assert_eq!(v[..7], prefix);
        assert_eq!(v[7..11], [1, 2, 3, 4]);
        assert_eq!(v[11], 1);
        assert_eq!(chunk_nonce(&prefix, 5, false)[7..], [0, 0, 0, 5, 0]);
    }

    /// BKP-5: a header asking for 1 GiB of Argon2 memory (or many passes) is
    /// refused before the KDF runs; without the check this test would try to
    /// allocate 1 GiB and take minutes.
    #[test]
    fn oversized_kdf_settings_in_a_header_are_refused_before_hashing() {
        let k = keys(Some("correct horse battery"));
        let file = sealed(b"secret data", &k);
        // Rewrite the header's recovery settings (the header is only
        // authenticated by the data chunks, which come after the key step).
        let len = u32::from_be_bytes(file[8..12].try_into().unwrap()) as usize;
        let header: serde_json::Value = serde_json::from_slice(&file[12..12 + len]).unwrap();
        for (field, value) in [("m_kib", 1024 * 1024), ("t", 1000), ("p", 64)] {
            let mut h = header.clone();
            let w = h["keys"].as_array_mut().unwrap().iter_mut().find(|w| w.get("m_kib").is_some()).expect("a recovery key");
            w[field] = value.into();
            let hb = serde_json::to_vec(&h).unwrap();
            let mut tampered = file[..8].to_vec();
            tampered.extend_from_slice(&(hb.len() as u32).to_be_bytes());
            tampered.extend_from_slice(&hb);
            tampered.extend_from_slice(&file[12 + len..]);
            let started = std::time::Instant::now();
            let e = decrypt(&mut &tampered[..], &mut vec![], None, Some("correct horse battery")).unwrap_err().to_string();
            assert!(e.contains("out of range"), "{field}: {e}");
            assert!(started.elapsed() < std::time::Duration::from_secs(2), "{field}: refused before the KDF ran");
        }
        // Our own settings are inside the limits, with room to spare.
        kdf_params_ok(KDF_M_KIB, KDF_T, KDF_P).unwrap();
        assert!(kdf_params_ok(KDF_MAX_M_KIB + 1, 2, 1).is_err());
        assert!(kdf_params_ok(4, 1, 1).is_err(), "Argon2's own minimum (8 KiB per lane)");
        assert!(kdf_params_ok(64, 0, 1).is_err() && kdf_params_ok(64, 1, 0).is_err());
    }

    fn keys(recovery: Option<&str>) -> Keys {
        // Cheap Argon2 settings in tests; the real ones are the constants.
        let recovery = recovery.map(|p| {
            let salt: [u8; 16] = rand::random();
            Recovery { salt: hex::encode(salt), m_kib: 64, t: 1, p: 1, key: hex::encode(derive(p, &salt, 64, 1, 1).unwrap()) }
        });
        Keys { device: rand::random(), recovery, older: vec![] }
    }

    fn sealed(data: &[u8], k: &Keys) -> Vec<u8> {
        let mut out = vec![];
        encrypt(Header { kind: "manual".into(), ..Default::default() }, k, &mut &data[..], &mut out).unwrap();
        out
    }

    #[test]
    fn round_trip_for_every_size_around_a_chunk() {
        let k = keys(None);
        for size in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, 2 * CHUNK + 5] {
            let data: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
            let enc = sealed(&data, &k);
            let mut back = vec![];
            let h = decrypt(&mut &enc[..], &mut back, Some(&k), None).unwrap();
            assert_eq!(back, data, "size {size}");
            assert_eq!(h.kind, "manual");
            assert!(!enc.windows(16).any(|w| size >= 16 && w == &data[..16]), "plain text never appears");
        }
    }

    #[test]
    fn the_header_is_readable_without_a_key() {
        let k = keys(Some("correct horse battery"));
        let enc = sealed(b"x", &k);
        let (h, _) = read_header(&mut &enc[..]).unwrap().unwrap();
        assert_eq!(h.cipher, "AES-256-GCM");
        assert_eq!(h.keys.len(), 2, "device and recovery");
        assert!(read_header(&mut &b"\x1f\x8b plain gzip"[..]).unwrap().is_none());
    }

    #[test]
    fn another_device_needs_the_recovery_passphrase() {
        let mine = keys(Some("correct horse battery"));
        let enc = sealed(b"secrets", &mine);
        let other = keys(None);
        let mut out = vec![];
        let e = decrypt(&mut &enc[..], &mut out, Some(&other), None).unwrap_err().to_string();
        assert!(e.contains("enter its recovery passphrase"), "{e}");
        let e = decrypt(&mut &enc[..], &mut vec![], Some(&other), Some("wrong passphrase!")).unwrap_err().to_string();
        assert!(e.contains("wrong recovery passphrase"), "{e}");
        decrypt(&mut &enc[..], &mut out, Some(&other), Some("correct horse battery")).unwrap();
        assert_eq!(out, b"secrets");
        // Without a recovery key, only the device that made it can open it.
        let only = sealed(b"s", &keys(None));
        let e = decrypt(&mut &only[..], &mut vec![], Some(&other), Some("anything at all")).unwrap_err().to_string();
        assert!(e.contains("no recovery passphrase"), "{e}");
    }

    #[test]
    fn tampering_and_truncation_are_caught() {
        let k = keys(None);
        let data = vec![5u8; 2 * CHUNK + 10];
        let enc = sealed(&data, &k);
        let mut flipped = enc.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 1;
        assert!(decrypt(&mut &flipped[..], &mut vec![], Some(&k), None).is_err(), "a changed byte");
        // Cut after the first whole chunk: every remaining chunk boundary is a
        // valid-looking end, but the "last" flag isn't there.
        let hlen = 12 + u32::from_be_bytes(enc[8..12].try_into().unwrap()) as usize;
        let first = 4 + CHUNK + TAG;
        let e = decrypt(&mut &enc[..hlen + first], &mut vec![], Some(&k), None).unwrap_err().to_string();
        assert!(e.contains("cut short"), "{e}");
        // A changed header (e.g. "kind") breaks every chunk.
        let mut h = enc.clone();
        let pos = h.windows(6).position(|w| w == b"manual").unwrap();
        h[pos..pos + 6].copy_from_slice(b"MANUAL");
        assert!(decrypt(&mut &h[..], &mut vec![], Some(&k), None).is_err(), "header bound to the data");
    }

    /// Every region of a small backup (magic, header length, header JSON,
    /// wrapped keys, chunk length, data, tag): one flipped bit anywhere, or a
    /// cut at any length, is refused, and nothing is written before the
    /// refusal (a restore never sees half a file). With a recovery key too.
    #[test]
    fn a_bit_flip_or_cut_anywhere_is_refused_and_writes_nothing() {
        for k in [keys(None), keys(Some("recovery words here"))] {
            let data: Vec<u8> = (0..300u32).map(|i| (i * 7) as u8).collect();
            let enc = sealed(&data, &k);
            let mut out = vec![];
            decrypt(&mut &enc[..], &mut out, Some(&k), None).unwrap();
            assert_eq!(out, data);
            for i in 0..enc.len() {
                for bit in [0u8, 7] {
                    let mut b = enc.clone();
                    b[i] ^= 1 << bit;
                    let mut out = vec![];
                    let r = decrypt(&mut &b[..], &mut out, Some(&k), None);
                    // A flip in JSON whitespace or key order could leave the
                    // header meaning the same; it is still bound to the data.
                    assert!(r.is_err(), "byte {i} bit {bit} accepted");
                    assert!(out.is_empty(), "byte {i}: {} bytes written before the refusal", out.len());
                }
            }
            for cut in 0..enc.len() {
                let mut out = vec![];
                assert!(decrypt(&mut &enc[..cut], &mut out, Some(&k), None).is_err(), "cut at {cut} accepted");
                assert!(out.is_empty(), "cut at {cut}: wrote {}", out.len());
            }
            // Extra bytes after the last chunk are refused too.
            let mut long = enc.clone();
            long.extend_from_slice(&[0; 20]);
            assert!(decrypt(&mut &long[..], &mut vec![], Some(&k), None).is_err(), "trailing data accepted");
        }
    }

    #[test]
    fn key_files_are_private_and_stable() {
        let d = crate::testtmp::dir("bkkeys");
        let _ = std::fs::remove_dir_all(&d);
        let (dev, rec) = (d.join("device.key"), d.join("recovery.json"));
        let a = load_keys(&dev, &rec).unwrap();
        let b = load_keys(&dev, &rec).unwrap();
        assert_eq!(a.device, b.device, "created once, then reused");
        assert!(a.recovery.is_none());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&dev).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(set_recovery(&rec, Some("short")).is_err(), "too short");
        assert!(set_recovery(&rec, Some("a long enough passphrase")).unwrap());
        let r = load_keys(&dev, &rec).unwrap().recovery.unwrap();
        assert!(!std::fs::read_to_string(&rec).unwrap().contains("a long enough passphrase"), "never the passphrase itself");
        assert_eq!((r.m_kib, r.t, r.p), (KDF_M_KIB, KDF_T, KDF_P));
        assert!(!set_recovery(&rec, None).unwrap());
        assert!(load_keys(&dev, &rec).unwrap().recovery.is_none());
    }

    #[test]
    fn hardware_aes_is_read_from_cpuinfo() {
        assert!(cpu_has_aes("processor\t: 0\nflags\t\t: fpu sse2 aes avx\n"));
        assert!(cpu_has_aes("Features\t: fp asimd aes pmull sha1\n"));
        assert!(!cpu_has_aes("Features\t: half thumb fastmult vfp edsp java tls\n"), "Pi Zero: software AES");
    }
}
