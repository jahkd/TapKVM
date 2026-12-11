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
}

pub fn ensure(data_dir: &Path, hostname: &str) -> anyhow::Result<TlsFiles> {
    let cert = data_dir.join("cert.pem");
    let key = data_dir.join("key.pem");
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
        std::fs::write(&cert, c.pem())?;
        write_private(&key, kp.serialize_pem().as_bytes())?;
        tracing::info!("generated a new self-signed TLS certificate in {}", data_dir.display());
    }
    let fingerprint = fingerprint_of_pem(&std::fs::read_to_string(&cert)?)?;
    Ok(TlsFiles { cert, key, fingerprint })
}

fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)?.write_all(data)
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
        std::fs::copy(&cert, &scert)?;
        std::fs::copy(&key, &skey)?;
    }
    let tmp = data_dir.join("key.pem.new");
    write_private(&tmp, key_pem.as_bytes())?;
    std::fs::write(data_dir.join("cert.pem.new"), cert_pem)?;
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
        let dir = std::env::temp_dir().join(format!("tapkvm-tls-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = ensure(&dir, "pi").unwrap();
        let b = ensure(&dir, "pi").unwrap();
        assert_eq!(a.fingerprint, b.fingerprint);
        assert_eq!(a.fingerprint.len(), 64);
        assert_eq!(pretty("abcd"), "AB:CD");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_certificate_install_validate_and_revert() {
        let dir = std::env::temp_dir().join(format!("tapkvm-tls-custom-{}", std::process::id()));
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
