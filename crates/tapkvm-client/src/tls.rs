//! TLS with **certificate pinning** (DECISIONS.md D4).
//!
//! TapKVM servers use self-signed certificates, so normal CA validation can't
//! work. Instead the client pins the SHA-256 of the server certificate:
//! * first contact (no pin yet): the connection is allowed, the fingerprint is
//!   recorded and shown to the user, who confirms it (trust on first use);
//! * afterwards: any other certificate is rejected, whatever its name.
//!
//! The TLS handshake signature is still verified, so a pinned certificate
//! can't be replayed by someone without its private key.

use rustls::DigitallySignedStruct;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

#[derive(Debug)]
pub struct PinVerifier {
    expected: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
    provider: Arc<CryptoProvider>,
}

pub fn fingerprint(der: &[u8]) -> String {
    hex::encode(Sha256::digest(der))
}

/// `AB:CD:…` for display.
pub fn pretty(fp: &str) -> String {
    fp.as_bytes().chunks(2).map(|c| std::str::from_utf8(c).unwrap_or("").to_uppercase()).collect::<Vec<_>>().join(":")
}

/// Accepts `AB:CD:..`, `abcd..`, with or without spaces.
pub fn normalize_fp(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_lowercase()
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fp = fingerprint(end_entity.as_ref());
        *self.seen.lock().unwrap() = Some(fp.clone());
        match &self.expected {
            Some(e) if *e != fp => Err(rustls::Error::General(format!(
                "server certificate changed! pinned {} but got {} — refusing to connect (if the server was reinstalled, remove and re-add it)",
                pretty(e),
                pretty(&fp)
            ))),
            _ => Ok(ServerCertVerified::assertion()),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// A rustls config pinned to `expected` (or TOFU if `None`), plus a slot that
/// receives the fingerprint actually presented by the server.
pub fn client_config(expected: Option<&str>) -> (Arc<rustls::ClientConfig>, Arc<Mutex<Option<String>>>) {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let seen = Arc::new(Mutex::new(None));
    let verifier =
        PinVerifier { expected: expected.filter(|s| !s.is_empty()).map(normalize_fp), seen: seen.clone(), provider: provider.clone() };
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("TLS 1.2/1.3 supported")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    (Arc::new(cfg), seen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_formats() {
        let fp = fingerprint(b"hello");
        assert_eq!(fp.len(), 64);
        assert_eq!(normalize_fp(&pretty(&fp)), fp);
        assert_eq!(normalize_fp("AB:cd 12"), "abcd12");
    }
}
