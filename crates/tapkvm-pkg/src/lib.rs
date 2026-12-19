//! TapKVM's update package (`.tapkvmpkg`, D89): one signed file with everything a new
//! version needs on a device — the server binary and the installer with its
//! scripts, service files, and board and OS profiles.
//!
//! `cargo xtask bundle` writes it ([`write`]); the root helper on the device
//! checks and unpacks it ([`open`], [`Opened::extract_to`]) before anything in
//! it is used.
//!
//! Layout (the whole file is gzip-compressed):
//!
//! ```text
//! b"TKVPKG1\n"
//! u32 big-endian  manifest length, then the manifest (JSON, see Manifest)
//! u32 big-endian  signature length (64), then the Ed25519 signature
//!                 over b"TKVPKG1\n" + the manifest bytes
//! the files' bytes, one after another, in manifest order
//! ```
//!
//! The manifest lists every file with its size, SHA-256 and mode, so the one
//! signature covers every byte. The reader checks the signature against the
//! device's trusted keys *before* parsing the manifest, refuses paths that
//! could leave the target folder, and checks each file's size and hash while
//! writing it, plus that nothing follows the last file.

pub mod release;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use ring::rand::SystemRandom;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MAGIC: &[u8; 8] = b"TKVPKG1\n";
pub const FORMAT: u32 = 1;
/// File name ending of a package.
pub const EXTENSION: &str = "tapkvmpkg";
const MAX_MANIFEST: usize = 256 * 1024;
const MAX_FILES: usize = 4000;
/// Unpacked size limit, well above a release (about 20 MB) but far below an SD card.
pub const MAX_TOTAL: u64 = 512 * 1024 * 1024;
const MAX_PATH: usize = 240;
const SIG_LEN: usize = 64;

/// What a package contains, signed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub format: u32,
    /// TapKVM version, e.g. "0.1.0".
    pub version: String,
    /// Rust target triple the binary was built for, e.g. "arm-unknown-linux-musleabihf".
    pub target: String,
    /// Unix time the package was made.
    pub created: u64,
    /// Git commit it was built from ("" when unknown).
    pub commit: String,
    /// [`key_id`] of the key that signed it.
    pub key: String,
    pub files: Vec<Entry>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Relative path inside the package, '/'-separated.
    pub path: String,
    pub size: u64,
    /// SHA-256, lowercase hex.
    pub sha256: String,
    /// 0o644 or 0o755 (other bits are refused).
    pub mode: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
fn err<T>(msg: impl Into<String>) -> Result<T, Error> {
    Err(Error(msg.into()))
}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error(format!("read/write failed: {e}"))
    }
}

/// Short, stable name of a public key: the first 8 bytes of its SHA-256, in hex.
pub fn key_id(public: &[u8]) -> String {
    hex::encode(&Sha256::digest(public)[..8])
}

/// A path is accepted only if it stays inside the target folder: relative,
/// no empty, `.` or `..` parts, and only letters, digits and `._-+@`.
pub fn safe_path(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= MAX_PATH
        && !p.starts_with('/')
        && p.split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && c.chars().all(|ch| ch.is_ascii_alphanumeric() || "._-+@".contains(ch)))
}

/// A signing key (Ed25519). The private part never goes into the repository.
pub struct Key {
    pair: Ed25519KeyPair,
}

impl Key {
    /// A new key, as PKCS#8 bytes to store (privately) and load with [`Key::from_pkcs8`].
    pub fn generate() -> Result<Vec<u8>, Error> {
        Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).map(|d| d.as_ref().to_vec()).map_err(|_| Error("key generation failed".into()))
    }
    pub fn from_pkcs8(bytes: &[u8]) -> Result<Self, Error> {
        Ed25519KeyPair::from_pkcs8(bytes).map(|pair| Key { pair }).map_err(|_| Error("not an Ed25519 private key (PKCS#8)".into()))
    }
    pub fn public(&self) -> &[u8] {
        self.pair.public_key().as_ref()
    }
    pub fn id(&self) -> String {
        key_id(self.public())
    }
    /// A detached signature over `msg` (used for a release's SHA256SUMS).
    pub fn sign(&self, msg: &[u8]) -> Vec<u8> {
        self.pair.sign(msg).as_ref().to_vec()
    }
}

/// Check a detached signature made with [`Key::sign`] against trusted public
/// keys; returns the id of the key that made it.
pub fn verify_detached(msg: &[u8], sig: &[u8], trusted: &[Vec<u8>]) -> Option<String> {
    trusted.iter().find(|k| UnparsedPublicKey::new(&ED25519, k.as_slice()).verify(msg, sig).is_ok()).map(|k| key_id(k))
}

/// One file to put in a package.
pub struct Source {
    pub path: String,
    pub mode: u32,
    pub data: Vec<u8>,
}

/// Write a signed package to `out` and return its manifest.
pub fn write<W: Write>(
    out: W,
    key: &Key,
    version: &str,
    target: &str,
    created: u64,
    commit: &str,
    files: &[Source],
) -> Result<Manifest, Error> {
    let mut seen = std::collections::HashSet::new();
    for f in files {
        if !safe_path(&f.path) {
            return err(format!("unsafe path in package: {:?}", f.path));
        }
        if !seen.insert(f.path.as_str()) {
            return err(format!("path twice in package: {}", f.path));
        }
        if f.mode != 0o644 && f.mode != 0o755 {
            return err(format!("{}: mode must be 644 or 755", f.path));
        }
    }
    let manifest = Manifest {
        format: FORMAT,
        version: version.into(),
        target: target.into(),
        created,
        commit: commit.into(),
        key: key.id(),
        files: files
            .iter()
            .map(|f| Entry { path: f.path.clone(), size: f.data.len() as u64, sha256: hex::encode(Sha256::digest(&f.data)), mode: f.mode })
            .collect(),
    };
    check_manifest(&manifest)?;
    write_raw(out, key, &manifest, files.iter().map(|f| f.data.as_slice()))?;
    Ok(manifest)
}

/// The bytes the signature covers.
fn signed_bytes(manifest: &[u8]) -> Vec<u8> {
    let mut m = MAGIC.to_vec();
    m.extend_from_slice(manifest);
    m
}

/// Write the layout without checking the manifest (the tests use this to make
/// packages a correct writer would refuse).
fn write_raw<'a, W: Write>(out: W, key: &Key, manifest: &Manifest, data: impl Iterator<Item = &'a [u8]>) -> Result<(), Error> {
    let json = serde_json::to_vec(manifest).map_err(|e| Error(e.to_string()))?;
    let sig = key.pair.sign(&signed_bytes(&json));
    let mut gz = GzEncoder::new(out, Compression::default());
    gz.write_all(MAGIC)?;
    gz.write_all(&(json.len() as u32).to_be_bytes())?;
    gz.write_all(&json)?;
    gz.write_all(&(SIG_LEN as u32).to_be_bytes())?;
    gz.write_all(sig.as_ref())?;
    for d in data {
        gz.write_all(d)?;
    }
    gz.finish()?.flush()?;
    Ok(())
}

/// Rules every manifest must meet, checked by the writer and again by the reader.
fn check_manifest(m: &Manifest) -> Result<(), Error> {
    if m.format != FORMAT {
        return err(format!("package format {} is not supported (this TapKVM reads format {FORMAT})", m.format));
    }
    if m.files.is_empty() || m.files.len() > MAX_FILES {
        return err("package has no files or too many");
    }
    let mut total = 0u64;
    let mut seen = std::collections::HashSet::new();
    for e in &m.files {
        if !safe_path(&e.path) {
            return err(format!("unsafe path in package: {:?}", e.path));
        }
        if !seen.insert(e.path.as_str()) {
            return err(format!("path twice in package: {}", e.path));
        }
        if e.mode != 0o644 && e.mode != 0o755 {
            return err(format!("{}: mode {:o} not allowed", e.path, e.mode));
        }
        if e.sha256.len() != 64 || !e.sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
            return err(format!("{}: bad checksum field", e.path));
        }
        total = total.saturating_add(e.size);
    }
    if total > MAX_TOTAL {
        return err("package is too large");
    }
    Ok(())
}

/// A package whose signature and manifest have been checked; the files are not
/// read yet.
pub struct Opened<R: Read> {
    pub manifest: Manifest,
    body: GzDecoder<R>,
}

fn read_u32<R: Read>(r: &mut R) -> Result<usize, Error> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).map_err(|_| Error("package is cut short".into()))?;
    Ok(u32::from_be_bytes(b) as usize)
}

/// Check a package's signature against `trusted` public keys (32 bytes each)
/// and its manifest against the rules. Nothing is written.
pub fn open<R: Read>(input: R, trusted: &[Vec<u8>]) -> Result<Opened<R>, Error> {
    let mut body = GzDecoder::new(input);
    let mut magic = [0u8; 8];
    body.read_exact(&mut magic).map_err(|_| Error("not an TapKVM update package (.tapkvmpkg)".into()))?;
    if &magic != MAGIC {
        return err("not an TapKVM update package (.tapkvmpkg)");
    }
    let len = read_u32(&mut body)?;
    if len == 0 || len > MAX_MANIFEST {
        return err("package manifest has an impossible size");
    }
    let mut json = vec![0u8; len];
    body.read_exact(&mut json).map_err(|_| Error("package is cut short".into()))?;
    if read_u32(&mut body)? != SIG_LEN {
        return err("package signature has the wrong size");
    }
    let mut sig = [0u8; SIG_LEN];
    body.read_exact(&mut sig).map_err(|_| Error("package is cut short".into()))?;
    let msg = signed_bytes(&json);
    let signer = trusted.iter().find(|k| UnparsedPublicKey::new(&ED25519, k.as_slice()).verify(&msg, &sig).is_ok());
    let Some(signer) = signer else {
        return err(if trusted.is_empty() {
            "no update keys are trusted on this device".to_string()
        } else {
            "the package is not signed by a key this device trusts (or it was changed after signing)".to_string()
        });
    };
    // Only now is the manifest read: it is signed.
    let manifest: Manifest = serde_json::from_slice(&json).map_err(|e| Error(format!("package manifest unreadable: {e}")))?;
    if manifest.key != key_id(signer) {
        return err("package names a different key than the one that signed it");
    }
    check_manifest(&manifest)?;
    Ok(Opened { manifest, body })
}

impl<R: Read> Opened<R> {
    /// Write the files into `dir`, which must exist and be empty. Each file's
    /// size and SHA-256 are checked as it is written; files are created new
    /// (never through an existing link), without setuid/setgid bits. On error
    /// `dir` may hold some files: the caller removes it.
    pub fn extract_to(mut self, dir: &Path) -> Result<Manifest, Error> {
        if fs::read_dir(dir)?.next().is_some() {
            return err("unpack folder is not empty");
        }
        let mut buf = vec![0u8; 64 * 1024];
        for e in &self.manifest.files {
            let path = dir.join(&e.path);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
                #[cfg(unix)]
                fs::set_permissions(parent, fs::Permissions::from_mode(0o755))?;
            }
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            // Unix modes only: updates are applied on Linux; other systems
            // (the Windows server build) only read packages.
            #[cfg(unix)]
            opts.mode(e.mode);
            let mut f = opts.open(&path)?;
            let mut left = e.size;
            let mut h = Sha256::new();
            while left > 0 {
                let n = (left as usize).min(buf.len());
                self.body.read_exact(&mut buf[..n]).map_err(|_| Error(format!("package is cut short in {}", e.path)))?;
                h.update(&buf[..n]);
                f.write_all(&buf[..n])?;
                left -= n as u64;
            }
            if hex::encode(h.finalize()) != e.sha256 {
                return err(format!("{} does not match its checksum: the package was changed or damaged", e.path));
            }
            f.sync_all()?;
            #[cfg(unix)]
            fs::set_permissions(&path, fs::Permissions::from_mode(e.mode))?;
        }
        let mut extra = [0u8; 1];
        match self.body.read(&mut extra) {
            Ok(0) => Ok(self.manifest),
            Ok(_) => err("package has data after its last file"),
            Err(e) => err(format!("package ends badly: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Key {
        Key::from_pkcs8(&Key::generate().unwrap()).unwrap()
    }
    fn files() -> Vec<Source> {
        vec![
            Source { path: "bin/tapkvm-server".into(), mode: 0o755, data: b"\x7fELF fake binary".to_vec() },
            Source { path: "src/scripts/setup-pi.sh".into(), mode: 0o755, data: b"#!/usr/bin/env bash\necho hi\n".to_vec() },
            Source { path: "src/deploy/tapkvm-server.service".into(), mode: 0o644, data: vec![b'x'; 200_000] },
        ]
    }
    fn package(k: &Key) -> Vec<u8> {
        let mut out = Vec::new();
        write(&mut out, k, "0.2.0", "arm-unknown-linux-musleabihf", 1, "abc", &files()).unwrap();
        out
    }
    fn tmpdir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("tapkvm-pkg-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn gunzip(b: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        GzDecoder::new(b).read_to_end(&mut v).unwrap();
        v
    }
    fn gzip(b: &[u8]) -> Vec<u8> {
        let mut g = GzEncoder::new(Vec::new(), Compression::default());
        g.write_all(b).unwrap();
        g.finish().unwrap()
    }

    #[test]
    fn detached_signatures() {
        let a = Key::from_pkcs8(&Key::generate().unwrap()).unwrap();
        let b = Key::from_pkcs8(&Key::generate().unwrap()).unwrap();
        let sig = a.sign(b"sums");
        assert_eq!(verify_detached(b"sums", &sig, &[a.public().to_vec()]), Some(a.id()));
        assert_eq!(verify_detached(b"sums!", &sig, &[a.public().to_vec()]), None, "changed text");
        assert_eq!(verify_detached(b"sums", &sig, &[b.public().to_vec()]), None, "other key");
    }

    #[test]
    fn a_signed_package_unpacks_byte_for_byte_with_its_modes() {
        let k = key();
        let pkg = package(&k);
        let dir = tmpdir("ok");
        let m = open(pkg.as_slice(), &[k.public().to_vec()]).unwrap().extract_to(&dir).unwrap();
        assert_eq!(m.version, "0.2.0");
        for f in files() {
            let p = dir.join(&f.path);
            assert_eq!(fs::read(&p).unwrap(), f.data, "{}", f.path);
            // Modes exist on Unix only; Windows keeps the bytes (the client
            // reads release files there, D153).
            #[cfg(unix)]
            assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o7777, f.mode, "{}", f.path);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_key_the_device_does_not_trust_is_refused_before_anything_is_written() {
        let pkg = package(&key());
        let e = open(pkg.as_slice(), &[key().public().to_vec()]).err().unwrap();
        assert!(e.0.contains("not signed by a key this device trusts"), "{e}");
        assert!(open(pkg.as_slice(), &[]).err().unwrap().0.contains("no update keys"));
    }

    #[test]
    fn a_changed_manifest_breaks_the_signature() {
        let k = key();
        let mut raw = gunzip(&package(&k));
        // Change the version inside the manifest ("0.2.0" -> "9.2.0").
        let at = raw.windows(5).position(|w| w == b"0.2.0").unwrap();
        raw[at] = b'9';
        let e = open(gzip(&raw).as_slice(), &[k.public().to_vec()]).err().unwrap();
        assert!(e.0.contains("changed after signing"), "{e}");
    }

    #[test]
    fn a_changed_file_is_caught_by_its_checksum() {
        let k = key();
        let mut raw = gunzip(&package(&k));
        let last = raw.len() - 10; // inside the last file's bytes
        raw[last] ^= 1;
        let dir = tmpdir("tamper");
        let e = open(gzip(&raw).as_slice(), &[k.public().to_vec()]).unwrap().extract_to(&dir).err().unwrap();
        assert!(e.0.contains("does not match its checksum"), "{e}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cut_short_or_with_extra_data_is_refused() {
        let k = key();
        let raw = gunzip(&package(&k));
        let dir = tmpdir("short");
        let e = open(gzip(&raw[..raw.len() - 1]).as_slice(), &[k.public().to_vec()]).unwrap().extract_to(&dir).err().unwrap();
        assert!(e.0.contains("cut short"), "{e}");
        let dir2 = tmpdir("extra");
        let mut more = raw.clone();
        more.push(0);
        let e = open(gzip(&more).as_slice(), &[k.public().to_vec()]).unwrap().extract_to(&dir2).err().unwrap();
        assert!(e.0.contains("after its last file"), "{e}");
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(dir2).unwrap();
    }

    #[test]
    fn paths_that_could_leave_the_folder_are_refused_even_when_signed() {
        for bad in ["../etc/passwd", "/etc/passwd", "a/../../b", "a//b", "./a", "a/.", "a b", "a\\b", ""] {
            assert!(!safe_path(bad), "{bad:?} accepted");
            // The writer refuses it…
            let k = key();
            let src = [Source { path: bad.into(), mode: 0o644, data: b"x".to_vec() }];
            assert!(write(Vec::new(), &k, "1", "t", 0, "", &src).is_err(), "{bad:?} written");
            // …and so does the reader, for a package signed by a trusted key that
            // a correct writer would never have made.
            let m = Manifest {
                format: FORMAT,
                version: "1".into(),
                target: "t".into(),
                created: 0,
                commit: String::new(),
                key: k.id(),
                files: vec![Entry { path: bad.into(), size: 1, sha256: hex::encode(Sha256::digest(b"x")), mode: 0o644 }],
            };
            let mut out = Vec::new();
            write_raw(&mut out, &k, &m, [b"x".as_slice()].into_iter()).unwrap();
            assert!(open(out.as_slice(), &[k.public().to_vec()]).is_err(), "{bad:?} opened");
        }
        assert!(safe_path("src/scripts/install/65-shell.sh"));
    }

    #[test]
    fn setuid_and_other_modes_are_refused() {
        let k = key();
        let src = [Source { path: "a".into(), mode: 0o4755, data: b"x".to_vec() }];
        assert!(write(Vec::new(), &k, "1", "t", 0, "", &src).is_err());
        let m = Manifest {
            format: FORMAT,
            version: "1".into(),
            target: "t".into(),
            created: 0,
            commit: String::new(),
            key: k.id(),
            files: vec![Entry { path: "a".into(), size: 1, sha256: hex::encode(Sha256::digest(b"x")), mode: 0o4755 }],
        };
        let mut out = Vec::new();
        write_raw(&mut out, &k, &m, [b"x".as_slice()].into_iter()).unwrap();
        assert!(open(out.as_slice(), &[k.public().to_vec()]).is_err());
    }

    #[test]
    fn not_a_package_at_all() {
        assert!(open(&b"plain text"[..], &[]).err().unwrap().0.contains("not an TapKVM update package"));
        assert!(open(gzip(b"ELF....").as_slice(), &[]).err().unwrap().0.contains("not an TapKVM update package"));
    }

    /// The layout with any manifest bytes and signature length, signed by `k`.
    fn signed_raw(k: &Key, json: &[u8], sig_len: u32, data: &[u8]) -> Vec<u8> {
        let sig = k.pair.sign(&signed_bytes(json));
        let mut raw = MAGIC.to_vec();
        raw.extend_from_slice(&(json.len() as u32).to_be_bytes());
        raw.extend_from_slice(json);
        raw.extend_from_slice(&sig_len.to_be_bytes());
        raw.extend_from_slice(sig.as_ref());
        raw.extend_from_slice(data);
        gzip(&raw)
    }

    fn manifest(k: &Key, files: Vec<Entry>) -> Manifest {
        Manifest { format: FORMAT, version: "1".into(), target: "t".into(), created: 0, commit: String::new(), key: k.id(), files }
    }

    fn entry(path: &str) -> Entry {
        Entry { path: path.into(), size: 1, sha256: hex::encode(Sha256::digest(b"x")), mode: 0o644 }
    }

    #[test]
    fn every_manifest_rule_is_checked_by_the_writer_and_the_reader() {
        let k = key();
        let x = |p: &str| Source { path: p.into(), mode: 0o644, data: b"x".to_vec() };
        let e = write(Vec::new(), &k, "1", "t", 0, "", &[x("a"), x("a")]).unwrap_err();
        assert_eq!(e.to_string(), "path twice in package: a");
        assert!(write(Vec::new(), &k, "1", "t", 0, "", &[]).unwrap_err().0.contains("no files"));
        let many: Vec<Source> = (0..=MAX_FILES).map(|i| x(&format!("f{i}"))).collect();
        assert!(write(Vec::new(), &k, "1", "t", 0, "", &many).unwrap_err().0.contains("too many"));
        let cases: Vec<(Manifest, &str)> = vec![
            (Manifest { format: 2, ..manifest(&k, vec![entry("a")]) }, "format 2 is not supported"),
            (manifest(&k, vec![]), "no files or too many"),
            (manifest(&k, vec![entry("a"), entry("a")]), "path twice"),
            (manifest(&k, vec![Entry { sha256: "AB".repeat(32), ..entry("a") }]), "bad checksum field"),
            (manifest(&k, vec![Entry { sha256: "ab".into(), ..entry("a") }]), "bad checksum field"),
            (manifest(&k, vec![Entry { size: MAX_TOTAL, ..entry("a") }, Entry { size: 1, ..entry("b") }]), "too large"),
        ];
        for (m, says) in cases {
            let mut out = Vec::new();
            write_raw(&mut out, &k, &m, [b"x".as_slice()].into_iter()).unwrap();
            let e = open(out.as_slice(), &[k.public().to_vec()]).err().unwrap();
            assert!(e.0.contains(says), "{says}: {e}");
        }
    }

    #[test]
    fn a_damaged_layout_is_refused_before_the_files() {
        let k = key();
        let trusted = [k.public().to_vec()];
        let mut raw = MAGIC.to_vec();
        raw.extend_from_slice(&0u32.to_be_bytes());
        assert!(open(gzip(&raw).as_slice(), &trusted).err().unwrap().0.contains("impossible size"));
        let mut raw = MAGIC.to_vec();
        raw.extend_from_slice(&(MAX_MANIFEST as u32 + 1).to_be_bytes());
        assert!(open(gzip(&raw).as_slice(), &trusted).err().unwrap().0.contains("impossible size"));
        assert!(open(gzip(MAGIC).as_slice(), &trusted).err().unwrap().0.contains("cut short"));
        let mut raw = MAGIC.to_vec();
        raw.extend_from_slice(&10u32.to_be_bytes());
        raw.extend_from_slice(b"{}");
        assert!(open(gzip(&raw).as_slice(), &trusted).err().unwrap().0.contains("cut short"));
        let json = serde_json::to_vec(&manifest(&k, vec![entry("a")])).unwrap();
        assert!(open(signed_raw(&k, &json, 63, b"x").as_slice(), &trusted).err().unwrap().0.contains("signature has the wrong size"));
        let mut cut = gunzip(&signed_raw(&k, &json, 64, b"x"));
        cut.truncate(MAGIC.len() + 4 + json.len() + 4 + 10);
        assert!(open(gzip(&cut).as_slice(), &trusted).err().unwrap().0.contains("cut short"));
        // Signed, but not a manifest; or naming another key.
        let e = open(signed_raw(&k, b"not json", 64, b"x").as_slice(), &trusted).err().unwrap();
        assert!(e.0.contains("manifest unreadable"), "{e}");
        let other = serde_json::to_vec(&Manifest { key: "0000000000000000".into(), ..manifest(&k, vec![entry("a")]) }).unwrap();
        let e = open(signed_raw(&k, &other, 64, b"x").as_slice(), &trusted).err().unwrap();
        assert!(e.0.contains("names a different key"), "{e}");
        assert!(Key::from_pkcs8(b"not a key").err().unwrap().0.contains("not an Ed25519 private key"));
    }

    #[test]
    fn unpacking_needs_an_empty_folder_and_a_whole_stream() {
        let k = key();
        let trusted = [k.public().to_vec()];
        let dir = tmpdir("not-empty");
        fs::write(dir.join("old"), b"x").unwrap();
        let e = open(package(&k).as_slice(), &trusted).unwrap().extract_to(&dir).err().unwrap();
        assert_eq!(e.to_string(), "unpack folder is not empty");
        fs::remove_dir_all(&dir).unwrap();
        // The compressed stream's end is missing: noticed after the last file.
        let pkg = package(&k);
        let dir = tmpdir("bad-end");
        let e = open(&pkg[..pkg.len() - 4], &trusted).unwrap().extract_to(&dir).err().unwrap();
        assert!(e.0.contains("package ends badly"), "{e}");
        fs::remove_dir_all(&dir).unwrap();
        // A folder that isn't there: an I/O error in words.
        let e = open(package(&k).as_slice(), &trusted).unwrap().extract_to(Path::new("/nonexistent/tapkvm-pkg")).err().unwrap();
        assert!(e.0.starts_with("read/write failed: "), "{e}");
    }
}
