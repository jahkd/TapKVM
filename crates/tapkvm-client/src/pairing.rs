//! Pairing links (docs/PROTOCOL.md, `POST /api/pair`): the admin page of a box
//! makes `tapkvm://pair?host=<host[:port]>&code=<6 digits>&fp=<sha256 hex>`, and
//! `&tunnel=<hostname>` while its remote access is on (D176). The fingerprint
//! comes with the code, so the certificate is pinned at once, and the one-time
//! code goes only to that certificate, on the own network of the box or through
//! its tunnel. The same rules as the Android app (`crates/tapkvm-mobile/src/pairing.rs`).

use crate::config::ServerEntry;

/// A pairing link, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairLink {
    /// `host:port`, read as the client reads addresses.
    pub host: String,
    /// The one-time code, 6 digits.
    pub code: String,
    /// The certificate of the box, SHA-256 in lowercase hex: pinned.
    pub fp: String,
    /// The tunnel hostname of the box, when its remote access is on (D176).
    pub tunnel: Option<String>,
}

const NOT_A_LINK: &str = "This is not a TapKVM pairing link.";
const NO_HOST: &str = "The pairing link has no box address.";
const BAD_CODE: &str = "The code in the pairing link must be 6 digits.";
const BAD_FP: &str = "The pairing link has no valid certificate fingerprint.";
const LONG_HOST: &str = "The box address in the pairing link is too long.";
/// The longest host name (RFC 1035).
const MAX_HOST: usize = 253;

/// Read a pairing link; the error says, in words, what is wrong with it.
pub fn parse(text: &str) -> Result<PairLink, String> {
    let t = text.trim();
    const PREFIX: &str = "tapkvm://pair?";
    if !t.get(..PREFIX.len()).is_some_and(|p| p.eq_ignore_ascii_case(PREFIX)) {
        return Err(NOT_A_LINK.into());
    }
    let (mut host, mut code, mut fp, mut tunnel) = (None, None, None, None);
    for part in t[PREFIX.len()..].split('&').filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        let slot = match k {
            "host" => &mut host,
            "code" => &mut code,
            "fp" => &mut fp,
            "tunnel" => &mut tunnel,
            _ => continue, // a newer box can add more
        };
        if slot.is_some() {
            return Err(format!("The pairing link names its {k} twice."));
        }
        // A value that is not valid percent-encoding is no value.
        *slot = Some(decode(v).unwrap_or_default());
    }
    let host: String =
        host.filter(|h| !h.is_empty() && !h.chars().any(|c| c.is_whitespace() || c.is_control() || "/@?#\\".contains(c))).ok_or(NO_HOST)?;
    // A host name, then at most ":65535" or the brackets of an IPv6 address.
    if host.len() > MAX_HOST + ":65535".len() + 2 {
        return Err(LONG_HOST.into());
    }
    let host = crate::config::normalize_address(&host);
    let name = host.rsplit_once(':').map_or(host.as_str(), |(h, _)| h);
    if name.trim_start_matches('[').trim_end_matches(']').len() > MAX_HOST {
        return Err(LONG_HOST.into());
    }
    let code = code.filter(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_digit())).ok_or(BAD_CODE)?;
    let fp =
        fp.map(|f| crate::tls::normalize_fp(&f)).filter(|f| f.len() == 64 && f.bytes().all(|b| b.is_ascii_hexdigit())).ok_or(BAD_FP)?;
    // Only a plain hostname is a tunnel; anything else is not used (D176).
    let tunnel = tunnel.and_then(|t| tapkvm_reach::tunnel_host(&t).ok().flatten());
    Ok(PairLink { host, code, fp, tunnel })
}

/// `%xx` decoded; `None` if the encoding or the text is broken.
fn decode(v: &str) -> Option<String> {
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Whether text is meant as a pairing link (a broken link is said, not taken
/// for the address of a box).
pub fn is_link(text: &str) -> bool {
    text.trim().get(..7).is_some_and(|p| p.eq_ignore_ascii_case("tapkvm:"))
}

/// What to do with the internet address of a box.
const USE_THE_LINK: &str = "To add a box over the internet, paste its pairing link into Add by address. \
     An admin makes the link on the admin page of the box: Clients & users → Add a client.";

/// The message for an internet address typed with no pairing link, when it is
/// the tunnel of a saved box. The client does not probe it: that is a first
/// contact through the tunnel, where the certificate cannot be checked (D176).
pub fn internet_name(typed: &str, servers: &[ServerEntry]) -> Option<String> {
    let host = tapkvm_reach::tunnel_host(typed).ok().flatten()?;
    let s = servers.iter().find(|s| s.tunnel.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(&host)))?;
    Some(format!("{host} is the internet address of \"{}\". The client does not add a box by its internet address. {USE_THE_LINK}", s.name))
}

/// The hint added when a typed hostname does not answer as a box: it can be the
/// internet address of a box, which only the pairing link adds.
pub fn hint_for(typed: &str) -> Option<&'static str> {
    let host = tapkvm_reach::tunnel_host(typed).ok().flatten()?;
    let local = host.parse::<std::net::IpAddr>().is_ok() || host.ends_with(".local");
    (!local).then_some("If this is the internet address of a box: paste its pairing link into Add by address. The internet address alone does not add a box.")
}

#[cfg(test)]
mod tests {
    use super::*;

    const FP: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn link(host: &str, code: &str, fp: &str) -> String {
        format!("tapkvm://pair?host={host}&code={code}&fp={fp}")
    }

    /// The link the admin page writes, and the ways people paste it.
    #[test]
    fn a_pairing_link_is_read() {
        let want = PairLink { host: "tapkvm.lan:443".into(), code: "123456".into(), fp: FP.into(), tunnel: None };
        for text in [
            link("tapkvm.lan", "123456", FP),
            format!("  {}\n", link("tapkvm.lan", "123456", FP)),
            link("tapkvm.lan", "123456", &crate::tls::pretty(FP)),
            link("tapkvm.lan", "123456", &FP.to_uppercase()).replace("tapkvm://pair", "TAPKVM://PAIR"),
            format!("tapkvm://pair?fp={FP}&v=2&code=123456&host=tapkvm.lan"),
        ] {
            assert_eq!(parse(&text), Ok(want.clone()), "{text:?}");
        }
        assert_eq!(parse(&link("10.0.0.5:8443", "000001", FP)).unwrap().host, "10.0.0.5:8443");
        assert_eq!(parse(&link("%5Bfe80%3A%3A1%5D%3A8443", "123456", FP)).unwrap().host, "[fe80::1]:8443");
    }

    /// A valid tunnel hostname is kept (in lower case); anything else is dropped,
    /// and the link still pairs on the own network of the box (D176).
    #[test]
    fn the_tunnel_of_a_link_is_kept_only_when_valid() {
        let with = |t: &str| parse(&format!("{}&tunnel={t}", link("tapkvm.lan", "123456", FP))).unwrap().tunnel;
        assert_eq!(with("kvm.example.com"), Some("kvm.example.com".into()));
        assert_eq!(with("KVM.Example.com"), Some("kvm.example.com".into()));
        assert_eq!(with("https%3A%2F%2Fkvm.example.com"), Some("kvm.example.com".into()));
        for bad in ["", "kvm", "kvm.example.com:8443", "user%40kvm.example.com", "-x.example.com", "10.0.0.1:443", "%zz"] {
            assert_eq!(with(bad), None, "{bad:?}");
        }
        let twice = format!("{}&tunnel=a.example.com&tunnel=b.example.com", link("tapkvm.lan", "123456", FP));
        assert!(parse(&twice).unwrap_err().contains("twice"));
    }

    /// A broken link says what is wrong; nothing is guessed.
    #[test]
    fn a_broken_pairing_link_says_what_is_wrong() {
        for (text, says) in [
            ("https://tapkvm.lan/".to_string(), "not a TapKVM pairing link"),
            (format!("tapkvm://pair?code=123456&fp={FP}"), "no box address"),
            (link("evil.lan/x", "123456", FP), "no box address"),
            (link("user@evil.lan", "123456", FP), "no box address"),
            (link("tapkvm.lan", "12345", FP), "6 digits"),
            (link("tapkvm.lan", "12a456", FP), "6 digits"),
            (link("tapkvm.lan", "123456", "abcd"), "fingerprint"),
            ("tapkvm://pair?host=tapkvm.lan&code=123456".to_string(), "fingerprint"),
            (format!("{}&host=other.lan", link("tapkvm.lan", "123456", FP)), "twice"),
            (link(&"a".repeat(300), "123456", FP), "too long"),
        ] {
            let e = parse(&text).unwrap_err();
            assert!(e.contains(says), "{text:?}: {e:?} should say {says:?}");
        }
    }

    #[test]
    fn a_pairing_link_is_told_from_an_address() {
        for t in ["tapkvm://pair?host=x", " TAPKVM://anything", "tapkvm:pair"] {
            assert!(is_link(t), "{t:?}");
        }
        for t in ["tapkvm.lan", "tapkvm.lan:8443", "https://tapkvm.lan", "10.0.0.5", ""] {
            assert!(!is_link(t), "{t:?}");
        }
    }

    /// The internet address of a saved box, typed with no pairing link, is never
    /// probed (that would be a first contact through the tunnel): the message
    /// points to the pairing link. The other names go to the check of the first
    /// contact (`tapkvm_reach::first_contact`), which refuses public addresses.
    #[test]
    fn an_internet_address_typed_alone_points_to_the_pairing_link() {
        let saved = [ServerEntry { address: "10.0.0.5".into(), tunnel: Some("kvm.example.com".into()), ..Default::default() }];
        for typed in ["kvm.example.com", " KVM.example.com ", "https://kvm.example.com/"] {
            let m = internet_name(typed, &saved).unwrap_or_else(|| panic!("{typed:?}"));
            assert!(m.contains("pairing link"), "{m}");
        }
        for typed in ["10.0.0.5", "other.example.com", "tapkvm.local", "kvm.example.com:8443"] {
            assert_eq!(internet_name(typed, &saved), None, "{typed:?}");
        }
        // A hostname that does not answer as a box: the hint names the pairing link.
        assert!(hint_for("kvm.example.com").is_some_and(|h| h.contains("pairing link")));
        for typed in ["10.0.0.5", "192.168.1.20:8443", "tapkvm.local", "[fe80::1]", "kvm.example.com:8443", "tapkvm"] {
            assert_eq!(hint_for(typed), None, "{typed:?}");
        }
    }
}
