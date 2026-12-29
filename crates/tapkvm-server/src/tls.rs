//! Self-signed TLS certificate (DECISIONS.md D4, D18).
//!
//! Generated on first run into `<data_dir>/cert.pem` + `key.pem` (key 0600).
//! Browsers show a one-time warning; apps pin the SHA-256 fingerprint of the
//! certificate (shown by `setup-pi.sh`, on the dashboard and in mDNS TXT `fp`).

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub struct TlsFiles {
    pub cert: PathBuf,
    pub key: PathBuf,
    /// Hex SHA-256 of the DER certificate, colon-free lowercase.
    pub fingerprint: String,
    /// The files were damaged, and this start replaced them: why.
    pub replaced: Option<String>,
}

pub fn ensure(data_dir: &Path, hostname: &str) -> anyhow::Result<TlsFiles> {
    let cert = data_dir.join("cert.pem");
    let key = data_dir.join("key.pem");
    let replaced = set_aside_damaged(data_dir)?;
    if !cert.exists() || !key.exists() {
        std::fs::create_dir_all(data_dir)?;
        // Names browsers may use: the bare host, mDNS, and the name under the
        // router's domain if it advertises one now (localname.rs). The
        // certificate is made once; apps pin its fingerprint, not its names.
        let mut names = vec![hostname.to_string(), format!("{hostname}.local"), "tapkvm.local".to_string(), "localhost".to_string()];
        let routed = crate::localname::fqdn(hostname);
        if !names.contains(&routed) {
            names.push(routed);
        }
        let mut params = rcgen::CertificateParams::new(names)?;
        params.distinguished_name.push(rcgen::DnType::CommonName, format!("TapKVM {hostname}"));
        params.distinguished_name.push(rcgen::DnType::OrganizationName, "TapKVM self-signed");
        params.subject_alt_names.push(rcgen::SanType::IpAddress("10.42.0.1".parse().unwrap()));
        params.subject_alt_names.push(rcgen::SanType::IpAddress("127.0.0.1".parse().unwrap()));
        params.not_before = rcgen::date_time_ymd(2024, 1, 1);
        params.not_after = rcgen::date_time_ymd(2124, 1, 1);
        let kp = rcgen::KeyPair::generate()?;
        let c = params.self_signed(&kp)?;
        write_file(&cert, c.pem().as_bytes(), 0o644)?;
        write_file(&key, kp.serialize_pem().as_bytes(), 0o600)?;
        tracing::info!("generated a new self-signed TLS certificate in {}", data_dir.display());
    }
    // `init` and `fingerprint` run as root, the server does not.
    #[cfg(unix)]
    repair_owner(data_dir, crate::db::owner_for(&key, crate::config::euid()), &|f, uid, gid| {
        std::os::unix::fs::fchown(f, Some(uid), Some(gid))
    });
    let fingerprint = fingerprint_of_pem(&std::fs::read_to_string(&cert)?)?;
    Ok(TlsFiles { cert, key, fingerprint, replaced })
}

/// A certificate or key that no program can use (a card that lost data): without this, the
/// server did not start again. Both files are kept as `*.damaged`. The self-signed pair
/// behind an uploaded one takes their place. If there is none, [`ensure`] makes a new one.
/// The apps then ask the user to compare the fingerprint, as for each new certificate.
/// A file that cannot be read is an error, and stays.
fn set_aside_damaged(data_dir: &Path) -> anyhow::Result<Option<String>> {
    let read = |name: &str| std::fs::read(data_dir.join(name));
    let usable = |c: &[u8], k: &[u8]| validate_pair(&String::from_utf8_lossy(c), &String::from_utf8_lossy(k)).map(|_| ());
    if !data_dir.join("cert.pem").exists() || !data_dir.join("key.pem").exists() {
        return Ok(None);
    }
    let Err(why) = usable(&read("cert.pem")?, &read("key.pem")?) else { return Ok(None) };
    for name in ["cert.pem", "key.pem"] {
        std::fs::rename(data_dir.join(name), data_dir.join(format!("{name}.damaged")))?;
    }
    let kept = matches!((read("cert.self.pem"), read("key.self.pem")), (Ok(c), Ok(k)) if usable(&c, &k).is_ok());
    if kept {
        std::fs::rename(data_dir.join("key.self.pem"), data_dir.join("key.pem"))?;
        std::fs::rename(data_dir.join("cert.self.pem"), data_dir.join("cert.pem"))?;
    } else {
        let _ = std::fs::remove_file(data_dir.join("cert.self.pem"));
        let _ = std::fs::remove_file(data_dir.join("key.self.pem"));
    }
    let now = if kept { "the self-signed certificate from before is back" } else { "TapKVM made a new one" };
    tracing::error!(
        "the TLS certificate was damaged ({why}), and {now}. Each app asks once to accept it: compare the fingerprint first. Check the storage of this device"
    );
    Ok(Some(format!("{now}: {why}")))
}

/// A new file for the owner of the folder, in place of what is at `path`.
fn write_file(path: &Path, data: &[u8], mode: u32) -> anyhow::Result<()> {
    use std::io::Write;
    let mut f = crate::db::create_with(path, mode)?;
    f.write_all(data)?;
    f.sync_all()?;
    Ok(())
}

/// The certificate and its key, and the self-signed pair behind an uploaded one.
#[cfg(unix)]
const FILES: [&str; 4] = ["cert.pem", "key.pem", "cert.self.pem", "key.self.pem"];

/// Give the files that another account has to `owner`: before 1.5.0, a command of root made
/// them for root, and the server cannot read such a key.
#[cfg(unix)]
fn repair_owner(data_dir: &Path, owner: Option<(u32, u32)>, chown: &dyn Fn(&std::fs::File, u32, u32) -> std::io::Result<()>) {
    use std::os::unix::fs::OpenOptionsExt;
    if owner.is_none() {
        return;
    }
    for name in FILES {
        // Without waiting for a pipe that somebody put there, and never through a link.
        let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(data_dir.join(name));
        match f.and_then(|f| crate::db::give_to(&f, owner, chown)) {
            Ok(true) => tracing::info!("{name} now belongs to the account of the server"),
            Ok(false) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!("{name} can belong to another account than the server: {e}"),
        }
    }
}

/// Can the server start with the certificate and key on the disk?
pub fn check_files(data_dir: &Path) -> anyhow::Result<()> {
    let read = |name: &str| std::fs::read(data_dir.join(name)).map(|b| String::from_utf8_lossy(&b).into_owned());
    validate_pair(&read("cert.pem")?, &read("key.pem")?).map(|_| ())
}

pub fn fingerprint_of_pem(pem: &str) -> anyhow::Result<String> {
    use base64::Engine;
    let b64: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    let der = base64::engine::general_purpose::STANDARD.decode(b64.trim())?;
    Ok(hex::encode(Sha256::digest(&der)))
}

/// Check an uploaded certificate chain + private key (G10): both parse, the
/// key is supported and belongs to the first certificate. Returns the leaf's
/// fingerprint.
pub fn validate_pair(cert_pem: &str, key_pem: &str) -> anyhow::Result<String> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let certs: Vec<CertificateDer<'static>> =
        CertificateDer::pem_slice_iter(cert_pem.as_bytes()).collect::<Result<_, _>>().map_err(|e| anyhow::anyhow!("certificate: {e:?}"))?;
    anyhow::ensure!(!certs.is_empty(), "no certificate found (expected -----BEGIN CERTIFICATE-----)");
    let key = PrivateKeyDer::from_pem_slice(key_pem.as_bytes()).map_err(|e| anyhow::anyhow!("private key: {e:?}"))?;
    let signer = rustls::crypto::ring::sign::any_supported_type(&key).map_err(|e| anyhow::anyhow!("private key: {e}"))?;
    let leaf = hex::encode(Sha256::digest(certs[0].as_ref()));
    rustls::sign::CertifiedKey::new(certs, signer)
        .keys_match()
        .map_err(|e| anyhow::anyhow!("the key does not match the certificate ({e})"))?;
    Ok(leaf)
}

/// Install an admin-provided certificate (G10). The self-signed pair is kept
/// as `*.self.pem` so [`revert_self_signed`] can bring it back.
pub fn install_custom(data_dir: &Path, cert_pem: &str, key_pem: &str) -> anyhow::Result<String> {
    let fp = validate_pair(cert_pem, key_pem)?;
    let (cert, key) = (data_dir.join("cert.pem"), data_dir.join("key.pem"));
    let (scert, skey) = (data_dir.join("cert.self.pem"), data_dir.join("key.self.pem"));
    if !scert.exists() && cert.exists() && key.exists() {
        write_file(&skey, &std::fs::read(&key)?, 0o600)?;
        write_file(&scert, &std::fs::read(&cert)?, 0o644)?;
    }
    let tmp = data_dir.join("key.pem.new");
    write_file(&tmp, key_pem.as_bytes(), 0o600)?;
    write_file(&data_dir.join("cert.pem.new"), cert_pem.as_bytes(), 0o644)?;
    std::fs::rename(data_dir.join("cert.pem.new"), &cert)?;
    std::fs::rename(&tmp, &key)?;
    Ok(fp)
}

/// Go back to the self-signed certificate (the kept one, or a new one).
pub fn revert_self_signed(data_dir: &Path, hostname: &str) -> anyhow::Result<String> {
    let (cert, key) = (data_dir.join("cert.pem"), data_dir.join("key.pem"));
    let (scert, skey) = (data_dir.join("cert.self.pem"), data_dir.join("key.self.pem"));
    if scert.exists() && skey.exists() {
        std::fs::rename(&scert, &cert)?;
        std::fs::rename(&skey, &key)?;
    } else {
        let _ = std::fs::remove_file(&cert);
        let _ = std::fs::remove_file(&key);
    }
    Ok(ensure(data_dir, hostname)?.fingerprint)
}

/// True when the active certificate was uploaded by an admin.
pub fn is_custom(data_dir: &Path) -> bool {
    data_dir.join("cert.self.pem").exists()
}

/// `AB:CD:...` form for humans.
pub fn pretty(fp: &str) -> String {
    fp.as_bytes().chunks(2).map(|c| std::str::from_utf8(c).unwrap_or("").to_uppercase()).collect::<Vec<_>>().join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_once_and_fingerprint_is_stable() {
        let dir = crate::testtmp::dir("tls-test");
        let _ = std::fs::remove_dir_all(&dir);
        let a = ensure(&dir, "pi").unwrap();
        let b = ensure(&dir, "pi").unwrap();
        assert_eq!(a.fingerprint, b.fingerprint);
        assert_eq!(a.fingerprint.len(), 64);
        assert_eq!(pretty("abcd"), "AB:CD");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `init` runs as root and the server does not: root gives each file to the owner of the
    /// folder, also one that an earlier command left with root. Never through a link.
    #[cfg(unix)]
    #[test]
    fn root_gives_the_files_to_the_owner_of_the_folder() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = crate::testtmp::dir("tls-owner");
        let _ = std::fs::remove_dir_all(&dir);
        ensure(&dir, "pi").unwrap();
        let mode = |f: &str| std::fs::metadata(dir.join(f)).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode("cert.pem"), mode("key.pem")), (0o644, 0o600));
        let me = std::fs::metadata(dir.join("key.pem")).unwrap();
        // Another account than the one that the files have now.
        let service = (me.uid() + 1, me.gid() + 1);
        let given = |owner: Option<(u32, u32)>| {
            let names = std::cell::RefCell::new(vec![]);
            repair_owner(&dir, owner, &|f, uid, gid| {
                assert_eq!((uid, gid), service);
                let ino = f.metadata()?.ino();
                names.borrow_mut().extend(FILES.iter().filter(|n| std::fs::metadata(dir.join(n)).is_ok_and(|m| m.ino() == ino)).copied());
                Ok(())
            });
            names.into_inner()
        };
        assert_eq!(given(Some(service)), ["cert.pem", "key.pem"]);
        assert!(given(None).is_empty(), "only root can give a file away");
        assert!(given(Some((me.uid(), me.gid()))).is_empty(), "nothing to repair");
        // A link in the folder of the service account can name any file of the system.
        let other = dir.join("other");
        std::fs::write(&other, "mine").unwrap();
        std::fs::remove_file(dir.join("cert.pem")).unwrap();
        std::os::unix::fs::symlink(&other, dir.join("cert.pem")).unwrap();
        std::fs::hard_link(&other, dir.join("key.self.pem")).unwrap();
        assert_eq!(given(Some(service)), ["key.pem"]);
        // A new file does not follow the link either.
        write_file(&dir.join("cert.pem"), b"new", 0o644).unwrap();
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "mine");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A card that loses data can leave zeros in the certificate or its key. The server
    /// starts then with another certificate: the self-signed one that was kept, or a new one.
    #[test]
    fn a_damaged_certificate_or_key_is_replaced_at_the_start() {
        for file in ["cert.pem", "key.pem"] {
            for damage in [vec![], vec![0u8; 700], b"-----BEGIN CERTIFICATE-----\nnot base64".to_vec()] {
                let dir = crate::testtmp::dir("tls-damaged");
                let _ = std::fs::remove_dir_all(&dir);
                let own = ensure(&dir, "pi").unwrap();
                assert!(own.replaced.is_none());
                check_files(&dir).unwrap();
                std::fs::write(dir.join(file), &damage).unwrap();
                assert!(check_files(&dir).is_err(), "{file}: the hourly check says it before the next start");
                let t = ensure(&dir, "pi").unwrap_or_else(|e| panic!("{file} {damage:?}: {e}"));
                assert_ne!(t.fingerprint, own.fingerprint);
                assert!(t.replaced.is_some(), "{file}: said, because the apps ask again");
                crate::tls_server::server_config(&t.cert, &t.key, crate::tls_server::CipherOrder::Auto).unwrap();
                assert_eq!(std::fs::read(dir.join(format!("{file}.damaged"))).unwrap(), damage, "kept beside it");
                let again = ensure(&dir, "pi").unwrap();
                assert!(again.fingerprint == t.fingerprint && again.replaced.is_none(), "once");
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
        // An uploaded certificate: back to the one that the apps saw before.
        let dir = crate::testtmp::dir("tls-damaged-custom");
        let _ = std::fs::remove_dir_all(&dir);
        let own = ensure(&dir, "pi").unwrap().fingerprint;
        let kp = rcgen::KeyPair::generate().unwrap();
        let c = rcgen::CertificateParams::new(vec!["kvm.example.com".into()]).unwrap().self_signed(&kp).unwrap();
        install_custom(&dir, &c.pem(), &kp.serialize_pem()).unwrap();
        std::fs::write(dir.join("key.pem"), [0u8; 200]).unwrap();
        let t = ensure(&dir, "pi").unwrap();
        assert_eq!(t.fingerprint, own);
        assert!(t.replaced.is_some() && !is_custom(&dir));
        // A file that cannot be read is no damage: nothing is replaced.
        std::fs::remove_file(dir.join("key.pem")).unwrap();
        std::fs::create_dir(dir.join("key.pem")).unwrap();
        assert!(ensure(&dir, "pi").is_err());
        assert!(dir.join("key.pem").is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_certificate_install_validate_and_revert() {
        let dir = crate::testtmp::dir("tls-custom");
        let _ = std::fs::remove_dir_all(&dir);
        let own = ensure(&dir, "pi").unwrap().fingerprint;
        // A "CA-issued" certificate: here just another rcgen pair.
        let kp = rcgen::KeyPair::generate().unwrap();
        let c = rcgen::CertificateParams::new(vec!["pi.tail1234.ts.net".into()]).unwrap().self_signed(&kp).unwrap();
        let (cert, key) = (c.pem(), kp.serialize_pem());
        let other = rcgen::KeyPair::generate().unwrap().serialize_pem();
        assert!(validate_pair(&cert, &other).unwrap_err().to_string().contains("does not match"));
        assert!(validate_pair("garbage", &key).is_err());
        assert!(validate_pair(&cert, "garbage").is_err());
        assert!(!is_custom(&dir));
        let fp = install_custom(&dir, &cert, &key).unwrap();
        assert_ne!(fp, own);
        assert!(is_custom(&dir));
        assert_eq!(ensure(&dir, "pi").unwrap().fingerprint, fp, "server now uses the uploaded certificate");
        assert_eq!(revert_self_signed(&dir, "pi").unwrap(), own, "original self-signed certificate restored");
        assert!(!is_custom(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
