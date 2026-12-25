//! The cryptography of every TLS connection of TapKVM, in one place (D187).
//!
//! `ring` stays: it builds for the ARMv6 of a Pi Zero W with a C compiler only. rustls marks
//! it as deprecated because it has no post-quantum key exchange. rustls also prefers P-384
//! since 0.23.48. On that processor P-384 takes 13 times as long as X25519, for each new
//! connection, so the order is ours.

use rustls::CipherSuite;
use rustls::crypto::CryptoProvider;
use rustls::crypto::ring::{self, kx_group};

/// For connections that a program of TapKVM opens. P-384 is last, for a server that has only that.
/// A computer without AES hardware asks for ChaCha20 first: a box with that hardware follows the
/// client, and AES in software costs a Pi Zero W much more for the same video (D194).
pub fn provider() -> CryptoProvider {
    provider_for(aes_in_hardware())
}

fn provider_for(aes: bool) -> CryptoProvider {
    #[allow(deprecated)] // see the text of this file
    let mut p = ring::default_provider();
    if !aes {
        p.cipher_suites.sort_by_key(|s| !is_chacha(s.suite()));
    }
    CryptoProvider { kx_groups: vec![kx_group::X25519, kx_group::SECP256R1, kx_group::SECP384R1], ..p }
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

pub fn is_chacha(s: CipherSuite) -> bool {
    matches!(
        s,
        CipherSuite::TLS13_CHACHA20_POLY1305_SHA256
            | CipherSuite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256
            | CipherSuite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256
    )
}

/// For the box. A rustls server takes P-384 whenever the client also has it, so it is not in
/// this list. Each browser and each TapKVM app has X25519.
pub fn server_provider() -> CryptoProvider {
    CryptoProvider { kx_groups: vec![kx_group::X25519, kx_group::SECP256R1], ..provider() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_aes_hardware_a_client_asks_for_chacha20_first() {
        let first = |aes| provider_for(aes).cipher_suites[0].suite();
        assert_eq!(first(false), CipherSuite::TLS13_CHACHA20_POLY1305_SHA256);
        assert_eq!(first(true), CipherSuite::TLS13_AES_256_GCM_SHA384);
        // Every suite stays, for a server that has only one of them.
        assert_eq!(provider_for(false).cipher_suites.len(), provider_for(true).cipher_suites.len());
        assert_eq!(provider().cipher_suites[0].suite(), first(aes_in_hardware()));
    }
}
