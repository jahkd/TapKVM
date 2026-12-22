//! TLS settings for the HTTPS server (web GUI, API, app streams) (DECISIONS.md D59).
//!
//! Measured on a Pi Zero W (ARMv6, no AES instructions), with `ring`:
//! AES-128-GCM 8.9 Mbit/s, AES-256-GCM 7.9 Mbit/s, ChaCha20-Poly1305 129 Mbit/s.
//! A 6 Mbit/s stream over AES would spend most of the CPU on encryption alone,
//! so on CPUs without AES hardware the server's cipher order wins and puts
//! ChaCha20-Poly1305 first. Every current browser and TapKVM's own apps support
//! it; AES stays available for any client that doesn't. On CPUs with AES
//! hardware (x86-64 AES-NI, ARMv8 crypto extensions) the client's order is
//! kept, since AES-GCM is then the faster one.
//!
//! The admin can override the automatic choice (setting `tls.cipher_order`:
//! `auto`, `chacha`, `aes`); every choice stays fully encrypted, only the
//! preferred cipher changes. A change applies to new connections at once.

use anyhow::{Context, Result};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{CipherSuite, ServerConfig};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Which cipher the server prefers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CipherOrder {
    /// ChaCha20 first without AES hardware, the client's order with it.
    Auto,
    /// ChaCha20-Poly1305 first, always.
    Chacha,
    /// AES-GCM first, always (the server's order).
    Aes,
}

impl CipherOrder {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" | "" => Some(Self::Auto),
            "chacha" => Some(Self::Chacha),
            "aes" => Some(Self::Aes),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Chacha => "chacha",
            Self::Aes => "aes",
        }
    }
    /// (ChaCha20 first?, server's order wins?) on this CPU.
    fn plan(&self) -> (bool, bool) {
        match self {
            Self::Auto if aes_in_hardware() => (false, false),
            Self::Auto | Self::Chacha => (true, true),
            Self::Aes => (false, true),
        }
    }
    /// Plain words for the admin page and the log.
    pub fn describe(&self) -> &'static str {
        match self.plan() {
            (true, _) => "ChaCha20-Poly1305 preferred",
            (false, true) => "AES-GCM preferred",
            (false, false) => "client's choice (AES in hardware)",
        }
    }
}

/// The running HTTPS server's TLS settings, so a new cipher order can be
/// applied without a restart.
static ACTIVE: Mutex<Option<(axum_server::tls_rustls::RustlsConfig, PathBuf, PathBuf)>> = Mutex::new(None);

/// Remember the running server's config and certificate files.
pub fn set_active(cfg: axum_server::tls_rustls::RustlsConfig, cert: &Path, key: &Path) {
    *ACTIVE.lock().unwrap() = Some((cfg, cert.to_path_buf(), key.to_path_buf()));
}

/// The running server's TLS settings (the tunnel serves the same, D159).
pub fn active_config() -> Option<Arc<rustls::ServerConfig>> {
    ACTIVE.lock().unwrap().as_ref().map(|(cfg, _, _)| cfg.get_inner())
}

/// Apply a new cipher order to new connections.
pub fn reload(order: CipherOrder) -> Result<()> {
    let g = ACTIVE.lock().unwrap();
    let Some((cfg, cert, key)) = g.as_ref() else { return Ok(()) };
    cfg.reload_from_config(Arc::new(server_config(cert, key, order)?));
    Ok(())
}

/// Whether this CPU encrypts AES-GCM in hardware.
pub fn aes_in_hardware() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("aes") && std::arch::is_x86_feature_detected!("pclmulqdq")
    }
    #[cfg(target_arch = "aarch64")]
    {
        std::arch::is_aarch64_feature_detected!("aes") && std::arch::is_aarch64_feature_detected!("pmull")
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        // 32-bit ARM (Pi Zero/1, 32-bit OS on Pi 2-4), RISC-V and others: assume not.
        false
    }
}

fn is_chacha(s: CipherSuite) -> bool {
    matches!(
        s,
        CipherSuite::TLS13_CHACHA20_POLY1305_SHA256
            | CipherSuite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256
            | CipherSuite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256
    )
}

/// The box's provider (D187), with ChaCha20 suites moved to the front when
/// `prefer_chacha`, or behind AES otherwise (stable sorts: the rest keep
/// their default order).
pub fn provider(prefer_chacha: bool) -> CryptoProvider {
    let mut p = tapkvm_reach::tls::server_provider();
    if prefer_chacha {
        p.cipher_suites.sort_by_key(|s| !is_chacha(s.suite()));
    } else {
        p.cipher_suites.sort_by_key(|s| is_chacha(s.suite()));
    }
    p
}

/// Server config from the PEM certificate chain and key.
pub fn server_config(cert: &Path, key: &Path, order: CipherOrder) -> Result<ServerConfig> {
    let (chacha_first, server_order) = order.plan();
    server_config_with(cert, key, chacha_first, server_order)
}

fn server_config_with(cert: &Path, key: &Path, chacha_first: bool, server_order: bool) -> Result<ServerConfig> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(cert)
        .with_context(|| format!("reading {}", cert.display()))?
        .collect::<Result<_, _>>()
        .with_context(|| format!("parsing {}", cert.display()))?;
    let key = PrivateKeyDer::from_pem_file(key).with_context(|| format!("reading {}", key.display()))?;
    let mut cfg = ServerConfig::builder_with_provider(Arc::new(provider(chacha_first)))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certs, key)?;
    // The server's order instead of the browser's (which lists AES first).
    cfg.ignore_client_order = server_order;
    // Same as axum-server's default.
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chacha_first_only_when_asked() {
        let p = provider(true);
        assert!(is_chacha(p.cipher_suites[0].suite()));
        let n = p.cipher_suites.iter().filter(|s| is_chacha(s.suite())).count();
        assert!(n >= 2, "TLS 1.3 and 1.2 ChaCha20 suites present");
        assert!(p.cipher_suites[..n].iter().all(|s| is_chacha(s.suite())));
        assert!(p.cipher_suites.iter().any(|s| s.suite() == CipherSuite::TLS13_AES_128_GCM_SHA256), "AES still offered");
        assert_eq!(provider(false).cipher_suites.len(), p.cipher_suites.len());
    }

    /// A real handshake: the client lists AES first (as browsers on PCs do);
    /// the server still picks ChaCha20 when it prefers it, and the client's
    /// choice otherwise.
    fn negotiate(chacha_first: bool, tls12_only: bool) -> CipherSuite {
        handshake(chacha_first, tls12_only, tapkvm_reach::tls::provider().kx_groups).0
    }

    /// D187: P-384 costs a Pi Zero W 13 times as much. The box takes X25519, also from a
    /// client that lists P-384 first.
    #[test]
    fn the_key_exchange_is_the_fast_one() {
        use rustls::crypto::ring::kx_group::{SECP256R1, SECP384R1, X25519};
        for tls12 in [false, true] {
            assert_eq!(handshake(false, tls12, vec![SECP384R1, X25519, SECP256R1]).1, rustls::NamedGroup::X25519, "tls12: {tls12}");
            assert_eq!(handshake(true, tls12, vec![SECP384R1, SECP256R1]).1, rustls::NamedGroup::secp256r1, "tls12: {tls12}");
        }
    }

    fn handshake(
        chacha_first: bool,
        tls12_only: bool,
        groups: Vec<&'static dyn rustls::crypto::SupportedKxGroup>,
    ) -> (CipherSuite, rustls::NamedGroup) {
        let dir = crate::testtmp::dir(&format!("tls-{chacha_first}-{tls12_only}-{}", groups.len()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = crate::tls::ensure(&dir, "test").unwrap();
        let server = Arc::new(server_config_with(&files.cert, &files.key, chacha_first, chacha_first).unwrap());
        let mut cp = tapkvm_reach::tls::provider();
        cp.cipher_suites.sort_by_key(|s| is_chacha(s.suite())); // AES first
        cp.kx_groups = groups;
        let versions: &[&rustls::SupportedProtocolVersion] = if tls12_only { &[&rustls::version::TLS12] } else { rustls::DEFAULT_VERSIONS };
        #[derive(Debug)]
        struct AnyCert;
        impl rustls::client::danger::ServerCertVerifier for AnyCert {
            fn verify_server_cert(
                &self,
                _: &CertificateDer,
                _: &[CertificateDer],
                _: &rustls::pki_types::ServerName,
                _: &[u8],
                _: rustls::pki_types::UnixTime,
            ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
                Ok(rustls::client::danger::ServerCertVerified::assertion())
            }
            fn verify_tls12_signature(
                &self,
                _: &[u8],
                _: &CertificateDer,
                _: &rustls::DigitallySignedStruct,
            ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
                Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
            }
            fn verify_tls13_signature(
                &self,
                _: &[u8],
                _: &CertificateDer,
                _: &rustls::DigitallySignedStruct,
            ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
                Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
            }
            fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
                tapkvm_reach::tls::provider().signature_verification_algorithms.supported_schemes()
            }
        }
        let client = rustls::ClientConfig::builder_with_provider(Arc::new(cp))
            .with_protocol_versions(versions)
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyCert))
            .with_no_client_auth();
        let mut c = rustls::ClientConnection::new(Arc::new(client), "test".try_into().unwrap()).unwrap();
        let mut s = rustls::ServerConnection::new(server).unwrap();
        for _ in 0..10 {
            let mut buf = Vec::new();
            c.write_tls(&mut buf).unwrap();
            s.read_tls(&mut buf.as_slice()).unwrap();
            s.process_new_packets().unwrap();
            let mut buf = Vec::new();
            s.write_tls(&mut buf).unwrap();
            c.read_tls(&mut buf.as_slice()).unwrap();
            c.process_new_packets().unwrap();
            if !c.is_handshaking() && !s.is_handshaking() {
                break;
            }
        }
        (s.negotiated_cipher_suite().unwrap().suite(), s.negotiated_key_exchange_group().unwrap().name())
    }

    #[test]
    fn server_order_wins_only_when_chacha_is_preferred() {
        assert_eq!(negotiate(true, false), CipherSuite::TLS13_CHACHA20_POLY1305_SHA256);
        assert!(is_chacha(negotiate(true, true)), "TLS 1.2 too");
        assert_eq!(negotiate(false, false), CipherSuite::TLS13_AES_256_GCM_SHA384, "client's order kept");
    }

    #[test]
    fn cipher_order_setting() {
        for s in ["auto", "chacha", "aes"] {
            assert_eq!(CipherOrder::parse(s).unwrap().as_str(), s);
        }
        assert_eq!(CipherOrder::parse(""), Some(CipherOrder::Auto));
        assert_eq!(CipherOrder::parse("none"), None, "there is no unencrypted choice");
        assert_eq!(CipherOrder::Chacha.plan(), (true, true));
        assert_eq!(CipherOrder::Aes.plan(), (false, true));
    }
}
