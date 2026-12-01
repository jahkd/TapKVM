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
        let names = vec![hostname.to_string(), format!("{hostname}.local"), "tapkvm.local".to_string(), "localhost".to_string()];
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
}
