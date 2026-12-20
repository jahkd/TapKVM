//! TPM 2.0 (D135): detection, and sealing the device key that encrypts the
//! secrets at rest, spoken directly to the kernel's TPM device (no
//! tpm2-tools or TSS library on the device).
//!
//! * **Detection:** `/sys/class/tpm/tpm*/tpm_version_major` ≥ 2 and its
//!   device, `/dev/tpmrm0` (the kernel's resource manager) or `/dev/tpm0`.
//! * **Sealing:** a primary storage key (ECC P-256, owner hierarchy, empty
//!   password) is derived again each time from the TPM's owner seed, so
//!   nothing persists in the TPM; the 32-byte key is sealed under it as a
//!   keyed-hash object (`fixedTPM`, `fixedParent`, `noDA`). The sealed blob
//!   only opens in the same TPM with the same owner seed: another TPM, or
//!   this one cleared, can't open it (anti-cloning).
//! * **Fingerprint:** SHA-256 of the primary key's public area: changes when
//!   the TPM is swapped or cleared.
//! * Every transient object is flushed again, also on errors.
//!
//! Tested against byte layouts and a fake TPM (unit tests); not yet run on a
//! TPM by the test suite (the development machine's TPM needs root).

use anyhow::{Context, Result, anyhow, bail};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const ST_NO_SESSIONS: u16 = 0x8001;
const ST_SESSIONS: u16 = 0x8002;
const CC_CREATE_PRIMARY: u32 = 0x131;
const CC_CREATE: u32 = 0x153;
const CC_LOAD: u32 = 0x157;
const CC_UNSEAL: u32 = 0x15E;
const CC_FLUSH_CONTEXT: u32 = 0x165;
const CC_GET_CAPABILITY: u32 = 0x17A;
const CC_GET_RANDOM: u32 = 0x17B;
const RH_OWNER: u32 = 0x4000_0001;
const RS_PW: u32 = 0x4000_0009;
const ALG_SHA256: u16 = 0x000B;
const ALG_KEYEDHASH: u16 = 0x0008;
const ALG_ECC: u16 = 0x0023;
const ALG_AES: u16 = 0x0006;
const ALG_CFB: u16 = 0x0043;
const ALG_NULL: u16 = 0x0010;
const ECC_NIST_P256: u16 = 0x0003;
const CAP_TPM_PROPERTIES: u32 = 6;
const PT_MANUFACTURER: u32 = 0x105;

const FIXED_TPM: u32 = 1 << 1;
const FIXED_PARENT: u32 = 1 << 4;
const SENSITIVE_DATA_ORIGIN: u32 = 1 << 5;
const USER_WITH_AUTH: u32 = 1 << 6;
const NO_DA: u32 = 1 << 10;
const RESTRICTED: u32 = 1 << 16;
const DECRYPT: u32 = 1 << 17;

/// A TPM 2.0 the kernel shows.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Detected {
    /// `tpm0`
    pub name: String,
    pub version_major: u32,
    /// `/dev/tpmrm0` or `/dev/tpm0`
    pub device: PathBuf,
}

/// TPM 2.0 or later, in `sys` (`/sys/class/tpm`) with its device in `dev` (`/dev`).
pub fn detect(sys: &Path, dev: &Path) -> Option<Detected> {
    let mut names: Vec<String> =
        std::fs::read_dir(sys).ok()?.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.starts_with("tpm")).collect();
    names.sort();
    names.into_iter().find_map(|name| {
        let major: u32 = std::fs::read_to_string(sys.join(&name).join("tpm_version_major")).ok()?.trim().parse().ok()?;
        if major < 2 {
            return None;
        }
        let rm = dev.join(name.replacen("tpm", "tpmrm", 1));
        let device = if rm.exists() { rm } else { dev.join(&name) };
        device.exists().then_some(Detected { name, version_major: major, device })
    })
}

/// This machine's TPM (Linux); never one elsewhere.
pub fn detect_here() -> Option<Detected> {
    if cfg!(target_os = "linux") { detect(Path::new("/sys/class/tpm"), Path::new("/dev")) } else { None }
}

/// The key sealed in the TPM: its two halves as the TPM made them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    pub private: Vec<u8>,
    pub public: Vec<u8>,
}

impl Blob {
    pub fn to_text(&self) -> String {
        format!("tpm1:{}:{}\n", hex::encode(&self.private), hex::encode(&self.public))
    }
    pub fn parse(t: &str) -> Result<Self> {
        let mut it = t.trim().split(':');
        if it.next() != Some("tpm1") {
            bail!("not a sealed key");
        }
        let private = hex::decode(it.next().unwrap_or_default())?;
        let public = hex::decode(it.next().unwrap_or_default())?;
        if private.is_empty() || public.is_empty() || it.next().is_some() {
            bail!("sealed key file is damaged");
        }
        Ok(Self { private, public })
    }
}

/// What the key handling needs from a TPM; faked in tests.
pub trait Sealer {
    fn manufacturer(&mut self) -> Result<String>;
    /// Identifies this TPM and its owner seed.
    fn fingerprint(&mut self) -> Result<String>;
    fn seal(&mut self, secret: &[u8]) -> Result<Blob>;
    fn unseal(&mut self, blob: &Blob) -> Result<Vec<u8>>;
    fn random(&mut self, n: u16) -> Result<Vec<u8>>;
}

/// Sends one command and returns the whole response.
pub trait Transport {
    fn call(&mut self, cmd: &[u8]) -> Result<Vec<u8>>;
}

/// The kernel's TPM character device.
pub struct DevTpm {
    file: std::fs::File,
    limit: std::time::Duration,
    /// A command timed out: the device is not used again by this process.
    stuck: bool,
}

/// How long one TPM command may take (D140). Making a primary key takes a
/// few seconds on slow TPMs; a TPM that hasn't answered by now never will,
/// and the device key must not keep the server from starting.
pub const COMMAND_LIMIT: std::time::Duration = std::time::Duration::from_secs(20);

impl DevTpm {
    pub fn open(path: &Path) -> Result<Self> {
        let file =
            std::fs::OpenOptions::new().read(true).write(true).open(path).with_context(|| {
                format!("opening {} (the tapkvm account must be in the group that owns it, usually tss)", path.display())
            })?;
        Ok(Self { file, limit: COMMAND_LIMIT, stuck: false })
    }
}

/// One command on a file-like device, given up after `limit`: the read and
/// write happen on a helper thread, which is left behind if the device never
/// answers (blocking reads of a character device can't be interrupted).
pub fn call_with_limit<F: Read + Write + Send + 'static>(mut dev: F, cmd: &[u8], limit: std::time::Duration) -> Result<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let cmd = cmd.to_vec();
    std::thread::Builder::new().name("tpm-call".into()).spawn(move || {
        let r = (|| -> std::io::Result<Vec<u8>> {
            dev.write_all(&cmd)?;
            let mut b = vec![0u8; 4096];
            let n = dev.read(&mut b)?;
            b.truncate(n);
            Ok(b)
        })();
        let _ = tx.send(r);
    })?;
    match rx.recv_timeout(limit) {
        Ok(r) => Ok(r?),
        Err(_) => Err(anyhow!("the TPM did not answer within {} s", limit.as_secs())),
    }
}

impl Transport for DevTpm {
    fn call(&mut self, cmd: &[u8]) -> Result<Vec<u8>> {
        anyhow::ensure!(!self.stuck, "the TPM stopped answering earlier");
        let r = call_with_limit(self.file.try_clone()?, cmd, self.limit);
        if r.as_ref().is_err_and(|e| e.to_string().contains("did not answer")) {
            self.stuck = true;
        }
        r
    }
}

// ------------------------------------------------------------ marshalling

fn head(tag: u16, cc: u32) -> Vec<u8> {
    let mut v = tag.to_be_bytes().to_vec();
    v.extend([0u8; 4]);
    v.extend(cc.to_be_bytes());
    v
}

fn done(mut v: Vec<u8>) -> Vec<u8> {
    let n = v.len() as u32;
    v[2..6].copy_from_slice(&n.to_be_bytes());
    v
}

/// The empty-password authorization (TPM_RS_PW).
fn pw_auth(v: &mut Vec<u8>) {
    v.extend(9u32.to_be_bytes());
    v.extend(RS_PW.to_be_bytes());
    v.extend(0u16.to_be_bytes()); // nonce
    v.push(0); // attributes
    v.extend(0u16.to_be_bytes()); // password
}

fn b2(v: &mut Vec<u8>, d: &[u8]) {
    v.extend((d.len() as u16).to_be_bytes());
    v.extend(d);
}

fn srk_template() -> Vec<u8> {
    let mut t = vec![];
    t.extend(ALG_ECC.to_be_bytes());
    t.extend(ALG_SHA256.to_be_bytes());
    t.extend((FIXED_TPM | FIXED_PARENT | SENSITIVE_DATA_ORIGIN | USER_WITH_AUTH | NO_DA | RESTRICTED | DECRYPT).to_be_bytes());
    t.extend(0u16.to_be_bytes()); // authPolicy
    t.extend(ALG_AES.to_be_bytes());
    t.extend(128u16.to_be_bytes());
    t.extend(ALG_CFB.to_be_bytes());
    t.extend(ALG_NULL.to_be_bytes()); // scheme
    t.extend(ECC_NIST_P256.to_be_bytes());
    t.extend(ALG_NULL.to_be_bytes()); // kdf
    t.extend(0u16.to_be_bytes()); // unique.x
    t.extend(0u16.to_be_bytes()); // unique.y
    t
}

fn seal_template() -> Vec<u8> {
    let mut t = vec![];
    t.extend(ALG_KEYEDHASH.to_be_bytes());
    t.extend(ALG_SHA256.to_be_bytes());
    t.extend((FIXED_TPM | FIXED_PARENT | USER_WITH_AUTH | NO_DA).to_be_bytes());
    t.extend(0u16.to_be_bytes()); // authPolicy
    t.extend(ALG_NULL.to_be_bytes()); // scheme
    t.extend(0u16.to_be_bytes()); // unique
    t
}

fn create_primary_cmd() -> Vec<u8> {
    let mut v = head(ST_SESSIONS, CC_CREATE_PRIMARY);
    v.extend(RH_OWNER.to_be_bytes());
    pw_auth(&mut v);
    v.extend(4u16.to_be_bytes()); // inSensitive: empty auth, empty data
    v.extend([0u8; 4]);
    b2(&mut v, &srk_template());
    b2(&mut v, &[]); // outsideInfo
    v.extend(0u32.to_be_bytes()); // creationPCR
    done(v)
}

fn create_cmd(parent: u32, secret: &[u8]) -> Vec<u8> {
    let mut v = head(ST_SESSIONS, CC_CREATE);
    v.extend(parent.to_be_bytes());
    pw_auth(&mut v);
    v.extend(((4 + secret.len()) as u16).to_be_bytes());
    v.extend(0u16.to_be_bytes()); // userAuth
    b2(&mut v, secret);
    b2(&mut v, &seal_template());
    b2(&mut v, &[]);
    v.extend(0u32.to_be_bytes());
    done(v)
}

fn load_cmd(parent: u32, blob: &Blob) -> Vec<u8> {
    let mut v = head(ST_SESSIONS, CC_LOAD);
    v.extend(parent.to_be_bytes());
    pw_auth(&mut v);
    b2(&mut v, &blob.private);
    b2(&mut v, &blob.public);
    done(v)
}

fn unseal_cmd(item: u32) -> Vec<u8> {
    let mut v = head(ST_SESSIONS, CC_UNSEAL);
    v.extend(item.to_be_bytes());
    pw_auth(&mut v);
    done(v)
}

fn flush_cmd(h: u32) -> Vec<u8> {
    let mut v = head(ST_NO_SESSIONS, CC_FLUSH_CONTEXT);
    v.extend(h.to_be_bytes());
    done(v)
}

fn random_cmd(n: u16) -> Vec<u8> {
    let mut v = head(ST_NO_SESSIONS, CC_GET_RANDOM);
    v.extend(n.to_be_bytes());
    done(v)
}

fn manufacturer_cmd() -> Vec<u8> {
    let mut v = head(ST_NO_SESSIONS, CC_GET_CAPABILITY);
    v.extend(CAP_TPM_PROPERTIES.to_be_bytes());
    v.extend(PT_MANUFACTURER.to_be_bytes());
    v.extend(1u32.to_be_bytes());
    done(v)
}

/// Reads a response after checking its header and return code.
#[derive(Debug)]
struct Rd<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Rd<'a> {
    fn new(b: &'a [u8]) -> Result<Self> {
        if b.len() < 10 {
            bail!("short TPM response");
        }
        let size = u32::from_be_bytes([b[2], b[3], b[4], b[5]]) as usize;
        let rc = u32::from_be_bytes([b[6], b[7], b[8], b[9]]);
        if rc != 0 {
            bail!("the TPM answered error 0x{rc:03x}");
        }
        if size != b.len() {
            bail!("TPM response length mismatch");
        }
        Ok(Self { b, at: 10 })
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let s = self.b.get(self.at..self.at + n).ok_or_else(|| anyhow!("truncated TPM response"))?;
        self.at += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        let s = self.take(2)?;
        Ok(u16::from_be_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Result<u32> {
        let s = self.take(4)?;
        Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn b2(&mut self) -> Result<&'a [u8]> {
        let n = self.u16()? as usize;
        self.take(n)
    }
}

/// A TPM over a [`Transport`].
pub struct Tpm<T: Transport> {
    pub(crate) t: T,
}

impl<T: Transport> Tpm<T> {
    pub fn new(t: T) -> Self {
        Self { t }
    }

    fn primary(&mut self) -> Result<(u32, Vec<u8>)> {
        let r = self.t.call(&create_primary_cmd())?;
        let mut rd = Rd::new(&r).context("creating the storage key")?;
        let h = rd.u32()?;
        let _params = rd.u32()?;
        let public = rd.b2()?.to_vec();
        Ok((h, public))
    }

    fn flush(&mut self, h: u32) {
        let _ = self.t.call(&flush_cmd(h));
    }
}

impl<T: Transport> Sealer for Tpm<T> {
    fn manufacturer(&mut self) -> Result<String> {
        let r = self.t.call(&manufacturer_cmd())?;
        let mut rd = Rd::new(&r)?;
        let _more = rd.u8()?;
        let _cap = rd.u32()?;
        if rd.u32()? == 0 {
            bail!("the TPM did not say its manufacturer");
        }
        let _prop = rd.u32()?;
        let v = rd.u32()?.to_be_bytes();
        Ok(v.iter().filter(|c| c.is_ascii_graphic()).map(|c| *c as char).collect())
    }

    fn fingerprint(&mut self) -> Result<String> {
        let (h, public) = self.primary()?;
        self.flush(h);
        Ok(hex::encode(&Sha256::digest(&public)[..16]))
    }

    fn seal(&mut self, secret: &[u8]) -> Result<Blob> {
        let (parent, _) = self.primary()?;
        let r = self.t.call(&create_cmd(parent, secret));
        self.flush(parent);
        let r = r?;
        let mut rd = Rd::new(&r).context("sealing the key")?;
        let _params = rd.u32()?;
        let private = rd.b2()?.to_vec();
        let public = rd.b2()?.to_vec();
        Ok(Blob { private, public })
    }

    fn unseal(&mut self, blob: &Blob) -> Result<Vec<u8>> {
        let (parent, _) = self.primary()?;
        let loaded = self.t.call(&load_cmd(parent, blob)).and_then(|r| {
            let mut rd = Rd::new(&r).context("loading the sealed key")?;
            rd.u32()
        });
        self.flush(parent);
        let item = loaded?;
        let r = self.t.call(&unseal_cmd(item));
        self.flush(item);
        let r = r?;
        let mut rd = Rd::new(&r).context("unsealing the key")?;
        let _params = rd.u32()?;
        Ok(rd.b2()?.to_vec())
    }

    fn random(&mut self, n: u16) -> Result<Vec<u8>> {
        let r = self.t.call(&random_cmd(n))?;
        let mut rd = Rd::new(&r)?;
        Ok(rd.b2()?.to_vec())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A device that never answers (D140): the call gives up after the
    /// limit instead of hanging the server's start; one that answers works.
    #[test]
    fn a_tpm_that_never_answers_times_out() {
        struct Never;
        impl std::io::Read for Never {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                std::thread::sleep(std::time::Duration::from_secs(3600));
                Ok(0)
            }
        }
        impl std::io::Write for Never {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let t0 = std::time::Instant::now();
        let e = call_with_limit(Never, &[0x80, 1], std::time::Duration::from_millis(200)).unwrap_err();
        assert!(e.to_string().contains("did not answer"), "{e}");
        assert!(t0.elapsed() < std::time::Duration::from_secs(2));
        let echo = std::io::Cursor::new(vec![1u8, 2, 3]);
        struct Rw(std::io::Cursor<Vec<u8>>);
        impl std::io::Read for Rw {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                self.0.read(b)
            }
        }
        impl std::io::Write for Rw {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        assert_eq!(call_with_limit(Rw(echo), &[9], std::time::Duration::from_secs(5)).unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn finds_tpm2_with_the_resource_manager_and_ignores_tpm12() {
        let d = crate::testtmp::dir("tpm-detect");
        let (sys, dev) = (d.join("sys"), d.join("dev"));
        std::fs::create_dir_all(sys.join("tpm0")).unwrap();
        std::fs::create_dir_all(&dev).unwrap();
        assert_eq!(detect(&sys, &dev), None, "no version, no device");
        std::fs::write(sys.join("tpm0/tpm_version_major"), "1\n").unwrap();
        std::fs::write(dev.join("tpm0"), "").unwrap();
        assert_eq!(detect(&sys, &dev), None, "TPM 1.2 is not used");
        std::fs::write(sys.join("tpm0/tpm_version_major"), "2\n").unwrap();
        assert_eq!(detect(&sys, &dev).unwrap().device, dev.join("tpm0"));
        std::fs::write(dev.join("tpmrm0"), "").unwrap();
        let t = detect(&sys, &dev).unwrap();
        assert_eq!((t.name.as_str(), t.version_major, t.device.clone()), ("tpm0", 2, dev.join("tpmrm0")));
        assert_eq!(detect(&d.join("missing"), &dev), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn commands_have_the_tpm2_layout() {
        let c = create_primary_cmd();
        assert_eq!(&c[..2], &[0x80, 0x02]);
        assert_eq!(u32::from_be_bytes(c[2..6].try_into().unwrap()) as usize, c.len());
        assert_eq!(u32::from_be_bytes(c[6..10].try_into().unwrap()), CC_CREATE_PRIMARY);
        assert_eq!(u32::from_be_bytes(c[10..14].try_into().unwrap()), RH_OWNER);
        assert_eq!(&c[14..23], &[0, 0, 0, 9, 0x40, 0, 0, 9, 0][..9], "password session");
        // The template: ECC, SHA-256, restricted decrypt storage key.
        let t = srk_template();
        assert_eq!(&t[..4], &[0, 0x23, 0, 0x0B]);
        assert_eq!(u32::from_be_bytes(t[4..8].try_into().unwrap()), 0x0003_0472);
        assert_eq!(u32::from_be_bytes(seal_template()[4..8].try_into().unwrap()), 0x0000_0452, "a sealed object: no sign/decrypt");
        let s = create_cmd(0x8000_0000, &[7; 32]);
        assert_eq!(u32::from_be_bytes(s[2..6].try_into().unwrap()) as usize, s.len());
        assert_eq!(&s[27..31], &[0, 36, 0, 0], "after header, parent and auth: sensitive size, empty auth");
        assert_eq!(&s[31..33], &[0, 32]);
        assert_eq!(flush_cmd(0x8000_0001), [0x80, 1, 0, 0, 0, 14, 0, 0, 1, 0x65, 0x80, 0, 0, 1]);
        assert_eq!(random_cmd(16), [0x80, 1, 0, 0, 0, 12, 0, 0, 1, 0x7B, 0, 16]);
    }

    #[test]
    fn errors_and_damage_in_responses_are_errors() {
        assert!(Rd::new(&[0x80, 1, 0, 0, 0, 10, 0, 0, 0x09, 0x22]).unwrap_err().to_string().contains("0x922"));
        assert!(Rd::new(&[0x80, 1, 0]).is_err());
        assert!(Rd::new(&[0x80, 1, 0, 0, 0, 99, 0, 0, 0, 0]).is_err(), "length mismatch");
        let mut r = Rd::new(&[0x80, 1, 0, 0, 0, 12, 0, 0, 0, 0, 0, 5]).unwrap();
        assert!(r.b2().is_err(), "a size past the end");
        assert!(Blob::parse("tpm1:00:").is_err() && Blob::parse("x:00:00").is_err() && Blob::parse("tpm1:zz:00").is_err());
        let b = Blob { private: vec![1, 2], public: vec![3] };
        assert_eq!(Blob::parse(&b.to_text()).unwrap(), b);
    }

    /// Answers like a TPM: one owner seed, objects sealed "under" it.
    pub struct FakeTransport {
        pub seed: u8,
        pub calls: Vec<u32>,
        pub flushed: Vec<u32>,
        next: u32,
        loaded: std::collections::HashMap<u32, Vec<u8>>,
        pub fail_unseal: bool,
    }

    impl FakeTransport {
        pub fn new(seed: u8) -> Self {
            Self { seed, calls: vec![], flushed: vec![], next: 0x8000_0000, loaded: Default::default(), fail_unseal: false }
        }
        fn reply(params: &[u8], handle: Option<u32>) -> Vec<u8> {
            let mut v = head(ST_SESSIONS, 0);
            if let Some(h) = handle {
                v.extend(h.to_be_bytes());
            }
            v.extend((params.len() as u32).to_be_bytes());
            v.extend(params);
            done(v)
        }
        fn err(rc: u32) -> Vec<u8> {
            done(head(ST_NO_SESSIONS, rc))
        }
    }

    impl Transport for FakeTransport {
        fn call(&mut self, c: &[u8]) -> Result<Vec<u8>> {
            let cc = u32::from_be_bytes(c[6..10].try_into().unwrap());
            self.calls.push(cc);
            let mut rd = Rd { b: c, at: 10 };
            Ok(match cc {
                CC_CREATE_PRIMARY => {
                    self.next += 1;
                    let mut p = vec![];
                    b2(&mut p, &[self.seed; 20]);
                    Self::reply(&p, Some(self.next))
                }
                CC_CREATE => {
                    let _parent = rd.u32()?;
                    rd.take(13)?;
                    let _size = rd.u16()?;
                    let _auth = rd.b2()?;
                    let secret: Vec<u8> = rd.b2()?.iter().map(|b| b ^ self.seed).collect();
                    let mut p = vec![];
                    b2(&mut p, &secret);
                    b2(&mut p, &[self.seed]);
                    Self::reply(&p, None)
                }
                CC_LOAD => {
                    let _parent = rd.u32()?;
                    rd.take(13)?;
                    let private = rd.b2()?.to_vec();
                    let public = rd.b2()?.to_vec();
                    if public != [self.seed] {
                        return Ok(Self::err(0x1DF)); // TPM_RC_INTEGRITY: not made by this TPM
                    }
                    self.next += 1;
                    self.loaded.insert(self.next, private.iter().map(|b| b ^ self.seed).collect());
                    Self::reply(&[0, 0], Some(self.next))
                }
                CC_UNSEAL => {
                    if self.fail_unseal {
                        return Ok(Self::err(0x98E));
                    }
                    let h = rd.u32()?;
                    let mut p = vec![];
                    b2(&mut p, self.loaded.get(&h).ok_or_else(|| anyhow!("not loaded"))?);
                    Self::reply(&p, None)
                }
                CC_FLUSH_CONTEXT => {
                    self.flushed.push(rd.u32()?);
                    done(head(ST_NO_SESSIONS, 0))
                }
                CC_GET_RANDOM => {
                    let n = rd.u16()?;
                    let mut p = vec![];
                    b2(&mut p, &vec![0xAB; n as usize]);
                    let mut v = head(ST_NO_SESSIONS, 0);
                    v.extend(p);
                    done(v)
                }
                CC_GET_CAPABILITY => {
                    let mut v = head(ST_NO_SESSIONS, 0);
                    v.push(0);
                    v.extend(CAP_TPM_PROPERTIES.to_be_bytes());
                    v.extend(1u32.to_be_bytes());
                    v.extend(PT_MANUFACTURER.to_be_bytes());
                    v.extend(*b"FAKE");
                    done(v)
                }
                _ => Self::err(0x143),
            })
        }
    }

    #[test]
    fn seals_and_unseals_and_always_flushes() {
        let mut t = Tpm::new(FakeTransport::new(9));
        assert_eq!(t.manufacturer().unwrap(), "FAKE");
        assert_eq!(t.random(8).unwrap(), vec![0xAB; 8]);
        let fp = t.fingerprint().unwrap();
        assert_eq!(fp.len(), 32);
        let blob = t.seal(&[5; 32]).unwrap();
        assert_ne!(blob.private, vec![5; 32], "the sealed half is not the key");
        assert_eq!(t.unseal(&blob).unwrap(), vec![5; 32]);
        let f = &t.t.flushed;
        assert_eq!(f.len(), 4, "primary (fingerprint), primary (seal), primary and item (unseal): {f:x?}");
        // Another TPM (or this one cleared) can't open it, and says who it is.
        let mut other = Tpm::new(FakeTransport::new(3));
        assert_ne!(other.fingerprint().unwrap(), fp);
        assert!(other.unseal(&blob).is_err());
        assert_eq!(other.t.flushed.len(), 2, "the primary is flushed after a failed load too");
    }
}
