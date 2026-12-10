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

use anyhow::{Context, Result};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{CipherSuite, ServerConfig};
use std::path::Path;
use std::sync::Arc;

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

/// The `ring` provider, with ChaCha20 suites moved to the front when `prefer_chacha`.
pub fn provider(prefer_chacha: bool) -> CryptoProvider {
    let mut p = rustls::crypto::ring::default_provider();
    if prefer_chacha {
        // Stable sort: ChaCha20 first, the rest in their default order.
        p.cipher_suites.sort_by_key(|s| !is_chacha(s.suite()));
    }
    p
}

/// Server config from the PEM certificate chain and key.
pub fn server_config(cert: &Path, key: &Path) -> Result<ServerConfig> {
    server_config_with(cert, key, !aes_in_hardware())
}

fn server_config_with(cert: &Path, key: &Path, chacha_first: bool) -> Result<ServerConfig> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(cert)
        .with_context(|| format!("reading {}", cert.display()))?
        .collect::<Result<_, _>>()
        .with_context(|| format!("parsing {}", cert.display()))?;
    let key = PrivateKeyDer::from_pem_file(key).with_context(|| format!("reading {}", key.display()))?;
    let mut cfg = ServerConfig::builder_with_provider(Arc::new(provider(chacha_first)))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certs, key)?;
    // The server's order (ChaCha20 first) instead of the browser's (AES first).
    cfg.ignore_client_order = chacha_first;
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
        let dir = std::env::temp_dir().join(format!("tapkvm-tls-{}-{chacha_first}-{tls12_only}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = crate::tls::ensure(&dir, "test").unwrap();
        let server = Arc::new(server_config_with(&files.cert, &files.key, chacha_first).unwrap());
        let mut cp = rustls::crypto::ring::default_provider();
        cp.cipher_suites.sort_by_key(|s| is_chacha(s.suite())); // AES first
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
                rustls::crypto::ring::default_provider().signature_verification_algorithms.supported_schemes()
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
        s.negotiated_cipher_suite().unwrap().suite()
    }

    #[test]
    fn server_order_wins_only_when_chacha_is_preferred() {
        assert_eq!(negotiate(true, false), CipherSuite::TLS13_CHACHA20_POLY1305_SHA256);
        assert!(is_chacha(negotiate(true, true)), "TLS 1.2 too");
        assert_eq!(negotiate(false, false), CipherSuite::TLS13_AES_256_GCM_SHA384, "client's order kept");
    }
}
