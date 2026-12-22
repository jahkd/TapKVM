//! The cryptography of every TLS connection of TapKVM, in one place (D187).
//!
//! `ring` stays: it builds for the ARMv6 of a Pi Zero W with a C compiler only. rustls marks
//! it as deprecated because it has no post-quantum key exchange. rustls also prefers P-384
//! since 0.23.48. On that processor P-384 takes 13 times as long as X25519, for each new
//! connection, so the order is ours.

use rustls::crypto::CryptoProvider;
use rustls::crypto::ring::{self, kx_group};

/// For connections that a program of TapKVM opens. P-384 is last, for a server that has only that.
pub fn provider() -> CryptoProvider {
    #[allow(deprecated)] // see the text of this file
    let p = ring::default_provider();
    CryptoProvider { kx_groups: vec![kx_group::X25519, kx_group::SECP256R1, kx_group::SECP384R1], ..p }
}

/// For the box. A rustls server takes P-384 whenever the client also has it, so it is not in
/// this list. Each browser and each TapKVM app has X25519.
pub fn server_provider() -> CryptoProvider {
    CryptoProvider { kx_groups: vec![kx_group::X25519, kx_group::SECP256R1], ..provider() }
}
