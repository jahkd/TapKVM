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
//! - `first_contact` (feature `client`): may the app make the first contact at a typed
//!   address (private addresses only)?
//! - `forward` (feature `client`): a loopback port in the app; each connection to it
//!   is one WebSocket to the tunnel, so the app's HTTPS and stream code runs
//!   unchanged, pinned as always.
//! - `page` (feature `client`): the box's admin page on a loopback port, for the
//!   browser or the app's own page view (D185).
//! - `restart` (feature `client`): the card that says that the box restarts after system
//!   updates, for both apps (D198).
//! - `route` (feature `client`): which way to reach a box: the private network
//!   first, the tunnel when that fails, and back to the private network as soon
//!   as it answers again ([`schedule::Schedule`]).
//! - `video_queue` (feature `client`): the pictures that wait for the video decoder of an app.

pub mod device;
pub mod pipe;
pub mod schedule;

#[cfg(feature = "client")]
pub mod first_contact;
#[cfg(feature = "client")]
pub mod forward;
#[cfg(feature = "client")]
pub mod page;
#[cfg(feature = "client")]
pub mod restart;
#[cfg(feature = "client")]
pub mod route;
pub mod tls;
#[cfg(feature = "client")]
pub mod video_queue;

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

/// A tunnel hostname as a person types it into a client (the box's *Internet
/// address*): empty is none, a plain hostname (with or without `https://` and a path)
/// is kept in lower case, anything else is refused with a reason to show.
pub fn tunnel_host(typed: &str) -> Result<Option<String>, &'static str> {
    let t = typed.trim();
    if t.is_empty() {
        return Ok(None);
    }
    match tunnel_url(t) {
        Some(url) => Ok(Some(url.trim_start_matches("wss://").trim_end_matches(E2E_PATH).to_string())),
        None => Err("The internet address is the tunnel's host name, like kvm.example.com."),
    }
}

#[cfg(test)]
mod host_tests {
    use super::*;

    /// What a person might paste from the box's Remote access card, and what is kept.
    #[test]
    fn a_typed_tunnel_host_is_kept_plain_or_refused() {
        assert_eq!(tunnel_host(""), Ok(None));
        assert_eq!(tunnel_host("   "), Ok(None));
        assert_eq!(tunnel_host("kvm.example.com"), Ok(Some("kvm.example.com".into())));
        assert_eq!(tunnel_host(" https://KVM.Example.com/e2e "), Ok(Some("kvm.example.com".into())));
        for bad in ["kvm", "kvm.example.com:8443", "10.0.0.1:443", "user@kvm.example.com", "-x.example.com"] {
            assert!(tunnel_host(bad).is_err(), "{bad:?}");
        }
    }
}

#[cfg(all(test, feature = "client"))]
mod testkit;
