//! TapKVM over the internet (D159), privately.
//!
//! The box runs a Cloudflare tunnel that reaches one thing only: a loopback
//! listener that takes a WebSocket at `/e2e` and runs the box's own TLS inside
//! it. Cloudflare ends the outer HTTPS at its edge and sees a WebSocket of
//! ciphertext; the app's TLS ends on the box, pinned to the box's certificate as
//! on the private network. Nothing readable (picture, keys, sign-in, token)
//! passes Cloudflare.
//!
//! - [`pipe`]: a WebSocket as a byte stream (both ends).
//! - `forward` (feature `client`): a loopback port in the app; each connection to it
//!   is one WebSocket to the tunnel, so the app's HTTPS and stream code runs
//!   unchanged, pinned as always.
//! - `route` (feature `client`): which way to reach a box: the private network
//!   first, the tunnel when that fails, and back to the private network as soon
//!   as it answers again ([`schedule::Schedule`]).

pub mod pipe;
pub mod schedule;

#[cfg(feature = "client")]
pub mod forward;
#[cfg(feature = "client")]
pub mod route;

/// The path on the box's tunnel listener; anything else is refused.
pub const E2E_PATH: &str = "/e2e";

/// `wss://host/e2e` for a tunnel's hostname (as the box's admin page shows it, with
/// or without `https://` and a path); `None` when it is not a plain hostname.
pub fn tunnel_url(host: &str) -> Option<String> {
    let h = host.trim();
    let h = h.strip_prefix("https://").or_else(|| h.strip_prefix("wss://")).unwrap_or(h);
    let h = h.split('/').next().unwrap_or("").to_ascii_lowercase();
    let ok = !h.is_empty()
        && h.len() <= 253
        && h.contains('.')
        && h.split('.').all(|l| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-'))
        && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.');
    ok.then(|| format!("wss://{h}{}", E2E_PATH))
}

#[cfg(all(test, feature = "client"))]
mod testkit;
