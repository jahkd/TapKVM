//! The first contact with a box at a typed address: is it allowed there?
//!
//! At the first contact, the app has no certificate to compare with: a person
//! compares the fingerprint. On the private network or a VPN, the box answers for
//! itself. On the internet, a proxy such as Cloudflare can answer in its place with
//! a certificate and a matching fingerprint of its own, and then take the password.
//! So the first contact goes to private addresses only. A box is added over the
//! internet with its pairing link, which holds the certificate (D176).
//!
//! [`check`] resolves the host once and gives back the addresses it checked. The
//! connection must go to [`Checked::addrs`] and never resolve the name again:
//! otherwise a changed DNS answer could lead it to another address. Pairing by link
//! and saved boxes do not come here: their certificate is pinned.

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

/// How long the name lookup may take.
pub const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);

/// An address where the first contact is allowed. Only [`check`] makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    host: String,
    port: u16,
    addrs: Vec<SocketAddr>,
}

impl Checked {
    /// The host in lower case, with no port and no brackets: the name to give to a
    /// resolver override (reqwest: `resolve_to_addrs(at.host(), at.addrs())`).
    pub fn host(&self) -> &str {
        &self.host
    }

    /// `host:port` for a URL, an IPv6 address in brackets.
    pub fn host_port(&self) -> String {
        if self.host.contains(':') { format!("[{}]:{}", self.host, self.port) } else { format!("{}:{}", self.host, self.port) }
    }

    /// The checked addresses, never empty: connect to these and to no other.
    pub fn addrs(&self) -> &[SocketAddr] {
        &self.addrs
    }
}

/// Why there is no first contact. The value is the host as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The text is not `host:port` with a plain host name or IP address.
    NotAnAddress(String),
    /// The name does not resolve (an ordinary "not found", not a refusal of the box).
    NotFound(String),
    /// The host is a public address, or a name with no private address. Point the user
    /// to the pairing link of the box.
    Public(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::NotAnAddress(h) => write!(f, "\"{h}\" is not a host name or an IP address."),
            Refused::NotFound(h) => write!(f, "The name \"{h}\" is not found."),
            Refused::Public(h) => write!(
                f,
                "\"{h}\" is an address on the internet. The app does not make the first contact there, because another computer can answer as the box. \
                 Use the pairing link of the box. An admin makes it on the admin page: Clients & users → Add a client. \
                 On the network of the box or over a VPN, you can type the private IP address of the box."
            ),
        }
    }
}

impl std::error::Error for Refused {}

/// Is the first contact allowed at this address? Yes for private, loopback,
/// link-local, unique-local and shared (100.64.0.0/10, VPNs) addresses. An IPv4
/// address inside IPv6 (IPv4-mapped, or NAT64 `64:ff9b::/96`) counts as that IPv4
/// address. Everything else is no.
pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let shared = a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64;
            a.is_private() || a.is_loopback() || a.is_link_local() || shared
        }
        IpAddr::V6(a) => match ipv4_inside(a) {
            Some(v4) => is_private(v4.into()),
            None => a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local(),
        },
    }
}

/// The IPv4 address that an IPv4-mapped (`::ffff:0:0/96`) or NAT64 (`64:ff9b::/96`)
/// address leads to.
fn ipv4_inside(a: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = a.segments();
    let nat64 = s[..6] == [0x64, 0xff9b, 0, 0, 0, 0];
    if nat64 { Some(Ipv4Addr::from((u32::from(s[6]) << 16) | u32::from(s[7]))) } else { a.to_ipv4_mapped() }
}

/// May the app make the first contact at `host_port` (`host:port`, as
/// `tapkvm_proto::normalize_address` writes it)? The name is resolved with the
/// system's resolver; only its private addresses are kept ([`is_private`]), and with
/// none it is refused. Nothing is sent to the box. Connect to [`Checked::addrs`] only, with no proxy.
pub async fn check(host_port: &str) -> Result<Checked, Refused> {
    check_with(host_port, |host, port| async move { Ok(tokio::net::lookup_host((host.as_str(), port)).await?.collect()) }).await
}

/// [`check`] with another resolver (an app's own, or a test's). `resolve` gets the
/// host name and the port, and is not called for an IP address.
pub async fn check_with<F, Fut>(host_port: &str, resolve: F) -> Result<Checked, Refused>
where
    F: FnOnce(String, u16) -> Fut,
    Fut: Future<Output = std::io::Result<Vec<SocketAddr>>>,
{
    let (host, port) = split(host_port).ok_or_else(|| Refused::NotAnAddress(host_port.to_string()))?;
    let addrs = match host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => match tokio::time::timeout(LOOKUP_TIMEOUT, resolve(host.clone(), port)).await {
            Ok(Ok(a)) if !a.is_empty() => a,
            _ => return Err(Refused::NotFound(host)),
        },
    };
    // A box at home can have a public IPv6 address beside its private ones: only the
    // private addresses are used, so nobody on the internet can answer.
    let addrs: Vec<SocketAddr> = addrs.into_iter().filter(|a| is_private(a.ip())).collect();
    if addrs.is_empty() {
        return Err(Refused::Public(host));
    }
    Ok(Checked { host, port, addrs })
}

/// The host (lower case, no brackets) and the port. Only plain names and IP
/// addresses: a host that a URL parser reads in another way ("010.0.0.1", "1.2",
/// "0x7f.1", "a@b") is refused, so the host checked is the host connected to.
fn split(host_port: &str) -> Option<(String, u16)> {
    let (host, port) = host_port.rsplit_once(':')?;
    let port = port.parse().ok().filter(|p| *p != 0)?;
    if let Some(v6) = host.strip_prefix('[') {
        return Some((v6.strip_suffix(']')?.parse::<Ipv6Addr>().ok()?.to_string(), port));
    }
    let plain = !host.is_empty() && host.len() <= 254 && host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    if !plain {
        return None;
    }
    let host = host.to_ascii_lowercase();
    let last = host.strip_suffix('.').unwrap_or(&host).rsplit('.').next().unwrap_or("");
    let numeric =
        last.bytes().all(|b| b.is_ascii_digit()) || last.strip_prefix("0x").is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit()));
    if numeric && host.parse::<Ipv4Addr>().is_err() {
        return None;
    }
    Some((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_private_addresses_are_allowed() {
        for (ip, want) in [
            // Private, loopback, link-local, shared (VPN).
            ("10.0.0.5", true),
            ("172.16.0.1", true),
            ("172.31.255.254", true),
            ("192.168.1.20", true),
            ("127.0.0.1", true),
            ("169.254.7.7", true),
            ("100.64.0.1", true),
            ("100.127.255.254", true),
            ("::1", true),
            ("fe80::1", true),
            ("febf::1", true),
            ("fc00::1", true),
            ("fd7a:115c:a1e0::5", true),
            // Beside those ranges.
            ("172.15.255.255", false),
            ("172.32.0.1", false),
            ("192.169.0.1", false),
            ("100.63.255.255", false),
            ("100.128.0.1", false),
            ("169.253.0.1", false),
            ("fec0::1", false),
            ("fe00::1", false),
            // Public, and no place for a box.
            ("8.8.8.8", false),
            ("104.16.0.1", false),
            ("203.0.113.5", false),
            ("0.0.0.0", false),
            ("255.255.255.255", false),
            ("224.0.0.251", false),
            ("::", false),
            ("ff02::1", false),
            ("2606:4700::1111", false),
            ("2001:db8::1", false),
            // IPv4 inside IPv6 counts as that IPv4 address.
            ("::ffff:192.168.1.20", true),
            ("::ffff:127.0.0.1", true),
            ("::ffff:100.64.0.1", true),
            ("::ffff:8.8.8.8", false),
            ("64:ff9b::10.0.0.5", true),
            ("64:ff9b::192.168.1.20", true),
            ("64:ff9b::8.8.8.8", false),
            ("64:ff9b::104.16.0.1", false),
            // Not the well-known NAT64 prefix, IPv4-compatible, 6to4, Teredo: no.
            ("64:ff9b:1::10.0.0.5", false),
            ("::10.0.0.5", false),
            ("2002:a00:5::1", false),
            ("2001:0:a00:5::1", false),
        ] {
            assert_eq!(is_private(ip.parse().unwrap()), want, "{ip}");
        }
    }

    fn answers(ips: &[&str]) -> impl FnOnce(String, u16) -> std::future::Ready<std::io::Result<Vec<SocketAddr>>> + use<> {
        let ips: Vec<IpAddr> = ips.iter().map(|i| i.parse().unwrap()).collect();
        move |_, port| std::future::ready(Ok(ips.into_iter().map(|i| SocketAddr::new(i, port)).collect()))
    }

    #[tokio::test]
    async fn only_the_private_addresses_of_a_name_are_used() {
        let ok = check_with("TapKVM.lan:8443", answers(&["192.168.1.20", "fd00::5"])).await.unwrap();
        assert_eq!((ok.host(), ok.host_port().as_str()), ("tapkvm.lan", "tapkvm.lan:8443"));
        assert_eq!(ok.addrs(), ["192.168.1.20:8443".parse().unwrap(), "[fd00::5]:8443".parse().unwrap()], "what was checked");
        // A box at home often has a public IPv6 address too (`tapkvm.local`): the first
        // contact then goes to its private addresses only.
        let home = check_with("tapkvm.local:443", answers(&["2001:db8::20", "192.168.1.20", "104.16.0.1"])).await.unwrap();
        assert_eq!(home.addrs(), ["192.168.1.20:443".parse().unwrap()], "never the public ones");
        for public in [&["104.16.0.1"][..], &["2606:4700::1", "104.16.0.1"], &["64:ff9b::104.16.0.1"]] {
            let e = check_with("kvm.example.com:443", answers(public)).await.unwrap_err();
            assert_eq!(e, Refused::Public("kvm.example.com".into()), "{public:?}");
            assert!(e.to_string().contains("pairing link"), "{e}");
        }
        // No answer, or an empty one: not found, not a refusal.
        let none = |_, _| std::future::ready(Err(std::io::Error::other("no such name")));
        let e = check_with("nowhere.lan:443", none).await.unwrap_err();
        assert_eq!(
            (e.clone(), e.to_string().as_str()),
            (Refused::NotFound("nowhere.lan".into()), "The name \"nowhere.lan\" is not found.")
        );
        assert_eq!(check_with("nowhere.lan:443", answers(&[])).await, Err(Refused::NotFound("nowhere.lan".into())));
    }

    #[tokio::test]
    async fn an_ip_address_is_checked_with_no_lookup() {
        for (at, host) in [("10.0.0.5:443", "10.0.0.5"), ("[fe80::1]:8443", "fe80::1"), ("[::1]:443", "::1")] {
            let c = check(at).await.unwrap();
            assert_eq!((c.host(), c.host_port().as_str(), c.addrs()), (host, at, &[at.parse().unwrap()][..]));
        }
        for at in ["203.0.113.5:443", "[2001:db8::1]:443", "[::ffff:8.8.8.8]:443"] {
            assert!(matches!(check(at).await, Err(Refused::Public(_))), "{at}");
        }
    }

    /// Hosts that a URL parser reads as another address than the resolver does.
    #[tokio::test]
    async fn a_host_with_two_readings_is_refused() {
        let hosts = [
            "010.0.0.1",
            "134744072",
            "10.1",
            "0x7f.1",
            "8.8.8.8.",
            "a@b.lan",
            "a b",
            "",
            "x/y",
            "x?y",
            "x#y",
            "%31",
            "[::1",
            "[10.0.0.1]",
        ];
        for host in hosts {
            let at = format!("{host}:443");
            assert_eq!(check_with(&at, answers(&["10.0.0.5"])).await, Err(Refused::NotAnAddress(at.clone())), "{host:?}");
        }
        for at in ["tapkvm.lan", "tapkvm.lan:0", "tapkvm.lan:99999", "tapkvm.lan:x"] {
            assert_eq!(check_with(at, answers(&["10.0.0.5"])).await, Err(Refused::NotAnAddress(at.into())), "{at}");
        }
    }
}
