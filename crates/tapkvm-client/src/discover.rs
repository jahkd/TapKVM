//! Find TapKVM servers on the local network via mDNS/DNS-SD (`_tapkvm._tcp.local.`).
//! Only works on the same LAN segment; over a VPN (e.g. Tailscale subnet
//! routes) add servers by address instead (DECISIONS.md D26).

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub name: String,
    /// `ip:port` (first IPv4 if available).
    pub address: String,
    /// Certificate fingerprint advertised in the TXT record (hint for pinning).
    pub fingerprint: String,
    /// Every address the box announces (it can be on Wi-Fi and on a cable), without a port.
    pub ips: Vec<std::net::IpAddr>,
}

/// A saved box, as [`unsaved`] compares it.
#[derive(Clone, Copy)]
pub struct Known<'a> {
    pub address: &'a str,
    pub fingerprint: &'a str,
}

/// The boxes found that are not saved yet. A box is the same one at another address or under a
/// name, so its certificate counts: the saved entry finds it at its new address (D192).
pub fn unsaved<'a>(found: &[Found], saved: impl Iterator<Item = Known<'a>> + Clone) -> Vec<Found> {
    let hex = |f: &str| f.replace(':', "").to_ascii_lowercase();
    found
        .iter()
        .filter(|f| {
            !saved.clone().any(|k| {
                let address = tapkvm_proto::normalize_address(k.address);
                if address == tapkvm_proto::normalize_address(&f.address) {
                    return true;
                }
                !f.fingerprint.is_empty() && hex(k.fingerprint) == hex(&f.fingerprint)
            })
        })
        .cloned()
        .collect()
}

/// Adds what one answer says. A box answers once for each network it is on: one entry, all addresses.
fn add(out: &mut Vec<Found>, f: Found) {
    let same = |o: &&mut Found| o.address == f.address || (!f.fingerprint.is_empty() && o.fingerprint == f.fingerprint);
    match out.iter_mut().find(same) {
        Some(o) => {
            // The answer over IPv6 can come first, with an address that no one can use without its
            // network: the IPv4 address takes its place.
            if o.address.starts_with('[') && !f.address.starts_with('[') {
                o.address = f.address.clone();
            }
            o.ips.extend(f.ips.iter().filter(|i| !o.ips.contains(i)).copied().collect::<Vec<_>>());
        }
        None => out.push(f),
    }
}

/// Browse for `timeout`, returning each server once.
pub fn browse(timeout: Duration) -> anyhow::Result<Vec<Found>> {
    let mut out: Vec<Found> = Vec::new();
    listen(timeout, |f, _| {
        add(&mut out, f);
        false
    })?;
    Ok(out)
}

/// Every address (`ip:port`) that announces the box with this certificate, for
/// `tapkvm_reach::route::set_finder` (D192). Anyone can announce it, so the search goes on
/// for a moment after the first answer (`full`: for its whole time), and the caller checks
/// each address.
pub fn find(fp: &str, full: bool) -> anyhow::Result<Vec<String>> {
    let mut answers: Vec<Vec<String>> = Vec::new();
    listen(Duration::from_millis(2500), |f, port| {
        answers.extend(claims(&f, port, fp));
        !full && !answers.is_empty()
    })?;
    Ok(in_turn(answers))
}

/// The addresses of one answer, when it is about the certificate `fp`.
fn claims(f: &Found, port: u16, fp: &str) -> Option<Vec<String>> {
    let same = !f.fingerprint.is_empty() && f.fingerprint.replace(':', "").to_ascii_lowercase() == fp;
    same.then(|| f.ips.iter().map(|ip| std::net::SocketAddr::new(*ip, port).to_string()).collect())
}

/// The first address of each answer, then the second of each: one device with many addresses
/// does not come before the others.
fn in_turn(answers: Vec<Vec<String>>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in 0..answers.iter().map(Vec::len).max().unwrap_or(0) {
        for a in answers.iter().filter_map(|v| v.get(n)) {
            if !out.contains(a) {
                out.push(a.clone());
            }
        }
    }
    out
}

/// Give each answer and its port to `got`. After it says `true`, listen 400 ms more at most.
///
/// Two ways at the same time (D250): mDNS with answers for the whole network, and one question
/// with an answer to this program only. Some systems do not pass the first kind on, as the
/// Android of FydeOS and some Wi-Fi networks.
fn listen(timeout: Duration, mut got: impl FnMut(Found, u16) -> bool) -> anyhow::Result<()> {
    let end = Instant::now() + timeout;
    let (tx, rx) = mpsc::channel();
    let direct = tx.clone();
    let asks = std::thread::Builder::new().spawn(move || ask(end, |f, port| direct.send((f, port)).is_ok()));
    let mdns = mdns_sd::ServiceDaemon::new().and_then(|m| m.browse(tapkvm_proto::MDNS_SERVICE).map(|rx| (m, rx)));
    let failed = mdns.as_ref().err().map(ToString::to_string);
    if let Ok((daemon, events)) = mdns {
        std::thread::Builder::new().spawn(move || {
            while let Some(left) = end.checked_duration_since(Instant::now()) {
                match events.recv_timeout(left) {
                    Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                        let ips = info.get_addresses().iter().map(|a| a.to_ip_addr()).collect();
                        let text = |k| info.get_property_val_str(k).unwrap_or("");
                        let name = info.get_property_val_str("name").unwrap_or(info.get_fullname());
                        let Some(f) = answer(name, text("fp"), ips, info.get_port()) else { continue };
                        if tx.send((f, info.get_port())).is_err() {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            let _ = daemon.shutdown();
        })?;
    } else {
        drop(tx);
        if let (Some(e), Err(_)) = (failed, asks) {
            anyhow::bail!("{e}");
        }
    }
    let mut deadline = end;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let Ok((f, port)) = rx.recv_timeout(left) else { break };
        if got(f, port) {
            deadline = deadline.min(Instant::now() + Duration::from_millis(400));
        }
    }
    Ok(())
}

/// One box. Its IPv4 address counts, if it has one.
fn answer(name: &str, fingerprint: &str, ips: Vec<IpAddr>, port: u16) -> Option<Found> {
    let ip = ips.iter().find(|a| a.is_ipv4()).or(ips.first())?;
    Some(Found { name: name.into(), address: SocketAddr::new(*ip, port).to_string(), fingerprint: fingerprint.into(), ips })
}

/// Ask from a port of our own: a box then answers to this port, and not to the network
/// (RFC 6762, 6.7). It asks again after 1 s, because a packet can get lost.
fn ask(end: Instant, mut got: impl FnMut(Found, u16) -> bool) {
    let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) else { return };
    let (mut next, mut buf) = (Instant::now(), [0u8; 9000]);
    while Instant::now() < end {
        if Instant::now() >= next {
            next += Duration::from_secs(1);
            let _ = socket.send_to(&question(), (Ipv4Addr::new(224, 0, 0, 251), 5353));
        }
        let wait = next.min(end).saturating_duration_since(Instant::now()).max(Duration::from_millis(10));
        if socket.set_read_timeout(Some(wait)).is_err() {
            return;
        }
        let Ok((n, _)) = socket.recv_from(&mut buf) else { continue };
        for (f, port) in boxes(&buf[..n]) {
            if !got(f, port) {
                return;
            }
        }
    }
}

const PTR: u16 = 12;
const TXT: u16 = 16;
const SRV: u16 = 33;

/// "Which boxes are there?"
fn question() -> Vec<u8> {
    let mut q = vec![0x54, 0x4B, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in tapkvm_proto::MDNS_SERVICE.trim_end_matches('.').split('.') {
        q.push(label.len() as u8);
        q.extend(label.as_bytes());
    }
    q.extend([0, 0, PTR as u8, 0, 1]);
    q
}

/// The boxes in one answer. Anyone on the network can send one: what is wrong in it is left out,
/// and the certificate is checked at the connection.
fn boxes(d: &[u8]) -> Vec<(Found, u16)> {
    records(d).unwrap_or_default()
}

fn records(d: &[u8]) -> Option<Vec<(Found, u16)>> {
    let half = |at: usize| Some(u16::from_be_bytes(d.get(at..at + 2)?.try_into().ok()?));
    // An answer, and no error.
    if half(2)? & 0x800F != 0x8000 {
        return None;
    }
    let mut at = 12;
    for _ in 0..half(4)? {
        at = name(d, at)?.1 + 4;
    }
    let count = u32::from(half(6)?) + u32::from(half(8)?) + u32::from(half(10)?);
    let (mut ptr, mut srv, mut txt, mut ips) = (vec![], vec![], vec![], vec![]);
    for _ in 0..count.min(256) {
        let (owner, next) = name(d, at)?;
        let (kind, len) = (half(next)?, usize::from(half(next + 8)?));
        let from = next + 10;
        let data = d.get(from..from + len)?;
        match (kind, len) {
            (PTR, _) if owner.eq_ignore_ascii_case(tapkvm_proto::MDNS_SERVICE) => ptr.push(name(d, from)?.0),
            (SRV, 7..) => srv.push((owner, half(from + 4)?, name(d, from + 6)?.0)),
            (TXT, _) => txt.push((owner, data)),
            (1, 4) => ips.push((owner, IpAddr::from(<[u8; 4]>::try_from(data).ok()?))),
            (28, 16) => ips.push((owner, IpAddr::from(<[u8; 16]>::try_from(data).ok()?))),
            _ => {}
        }
        at = from + len;
    }
    let found = ptr.iter().filter_map(|instance| {
        let (_, port, host) = srv.iter().find(|(o, ..)| o == instance)?;
        let text = txt.iter().find(|(o, _)| o == instance).map_or(&[][..], |(_, t)| t);
        let ips = ips.iter().filter(|(o, _)| o == host).map(|(_, ip)| *ip).collect();
        let own = value(text, "name").unwrap_or_else(|| instance.clone());
        Some((answer(&own, &value(text, "fp").unwrap_or_default(), ips, *port)?, *port))
    });
    Some(found.collect())
}

/// The name at a place, with a dot at its end, and the place after it.
fn name(d: &[u8], mut at: usize) -> Option<(String, usize)> {
    let (mut out, mut after) = (String::new(), None);
    // Each step is a part of the name or a jump to an earlier place: a circle ends here.
    for _ in 0..64 {
        let len = usize::from(*d.get(at)?);
        match len {
            0 => return Some((out, after.unwrap_or(at + 1))),
            0xC0.. => {
                after.get_or_insert(at + 2);
                at = (len & 0x3F) << 8 | usize::from(*d.get(at + 1)?);
            }
            1..64 => {
                out.push_str(&String::from_utf8_lossy(d.get(at + 1..at + 1 + len)?));
                out.push('.');
                at += 1 + len;
            }
            _ => return None,
        }
    }
    None
}

/// The value of a key in a TXT record.
fn value(mut text: &[u8], key: &str) -> Option<String> {
    while let Some((len, rest)) = text.split_first() {
        let (entry, next) = rest.split_at_checked(usize::from(*len))?;
        if let Some((k, v)) = std::str::from_utf8(entry).ok().and_then(|e| e.split_once('='))
            && k.eq_ignore_ascii_case(key)
        {
            return Some(v.to_string());
        }
        text = next;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, ips: &[&str], fp: &str) -> Found {
        Found {
            name: name.into(),
            address: format!("{}:443", ips[0]),
            fingerprint: fp.into(),
            ips: ips.iter().map(|i| i.parse().unwrap()).collect(),
        }
    }

    /// An answer as a box sends it: the question, then PTR, SRV, TXT, A and AAAA, with names that
    /// point back into it.
    fn packet() -> Vec<u8> {
        let mut d = question();
        d[2] = 0x84;
        (d[7], d[11]) = (1, 4);
        let mut record = |owner: &[u8], kind: u16, data: &[u8]| {
            d.extend(owner);
            d.extend(kind.to_be_bytes());
            d.extend([0, 1, 0, 0, 0, 10]);
            d.extend((data.len() as u16).to_be_bytes());
            d.extend(data);
            d.len() - data.len()
        };
        let box_name = record(&[0xC0, 12], PTR, b"\x04rack\xC0\x0C") as u8;
        let service = [0xC0, box_name];
        let srv = record(&service, SRV, b"\0\0\0\0\x20\xFB\x04rack\x05local\0") as u8;
        let text: Vec<u8> = ["v=1", "FP=ab:cd", "name=Rack DVR"].iter().flat_map(|e| [&[e.len() as u8], e.as_bytes()].concat()).collect();
        record(&service, TXT, &text);
        record(&[0xC0, srv + 6], 28, &[0xFD, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5]);
        record(&[0xC0, srv + 6], 1, &[192, 0, 2, 20]);
        d
    }

    #[test]
    fn a_box_that_answers_only_this_app_is_found() {
        let want = Found {
            name: "Rack DVR".into(),
            address: "192.0.2.20:8443".into(),
            fingerprint: "ab:cd".into(),
            ips: ["fd00::5", "192.0.2.20"].map(|i| i.parse().unwrap()).to_vec(),
        };
        assert_eq!(boxes(&packet()), [(want, 8443)]);
        assert_eq!(boxes(&question()), [], "a question is no answer");
        let mut other = packet();
        let at = other.windows(7).position(|w| w == b"_tapkvm").unwrap();
        other[at + 1] = b'x';
        assert_eq!(boxes(&other), [], "another service");
    }

    /// Anyone on the network can send such a packet.
    #[test]
    fn a_damaged_answer_does_no_harm() {
        let good = packet();
        for cut in 0..good.len() {
            boxes(&good[..cut]);
        }
        for at in 0..good.len() {
            for v in [0, 1, 0x3F, 0x40, 0xC0, 0xFF] {
                let mut bad = good.clone();
                bad[at] = v;
                boxes(&bad);
            }
        }
        // A name that points to itself.
        assert_eq!(name(&[0xC0, 0], 0), None);
        assert_eq!(value(&[200, b'a'], "a"), None);
    }

    fn names(found: &[Found], saved: &[(&str, &str)]) -> Vec<String> {
        let known = saved.iter().map(|(address, fingerprint)| Known { address, fingerprint });
        unsaved(found, known).into_iter().map(|f| f.name).collect()
    }

    /// 1.3.0: a saved box was listed again as a new one when it was saved by its name, or when
    /// it has a second address.
    #[test]
    fn a_saved_box_is_not_listed_again() {
        let f = [found("rack", &["192.168.1.20", "192.168.1.21"], "abcd"), found("lab", &["192.168.1.30"], "ef01")];
        assert_eq!(names(&f, &[]), ["rack", "lab"]);
        for saved in ["192.168.1.20", "192.168.1.20:443", "192.168.1.21:443", "rack.local", "100.64.0.9:443", "kvm.example.com"] {
            assert_eq!(names(&f, &[(saved, "AB:CD")]), ["lab"], "{saved}");
        }
    }

    #[test]
    fn another_box_stays_in_the_list() {
        let f = [found("rack", &["192.168.1.20"], "abcd"), found("old", &["192.168.1.40"], "")];
        assert_eq!(names(&f, &[("192.168.1.99", "1234"), ("rack2.local", "")]), ["rack", "old"], "no certificate is not the same one");
        assert_eq!(names(&f, &[("192.168.1.40", "9999")]), ["rack"], "the same address is the same entry");
    }

    /// The router gave the box another address: the saved entry finds it there (D192), so it is
    /// not a new box. Before, it was listed again and saved twice.
    #[test]
    fn a_box_that_moved_is_still_the_saved_one() {
        let f = [found("rack", &["192.168.1.55"], "abcd")];
        assert_eq!(names(&f, &[("192.168.1.20:443", "abcd")]), Vec::<String>::new());
        assert_eq!(names(&f, &[("192.168.1.20:443", "ef01")]), ["rack"]);
    }

    /// The search for one box: each address and port that announces its certificate, once.
    #[test]
    fn the_search_takes_only_the_certificate_it_looks_for() {
        let ask = |f: Found| claims(&f, 8443, "abcd");
        let rack = ask(found("rack", &["192.168.1.55", "fd00::5"], "AB:CD")).unwrap();
        assert_eq!(rack, ["192.168.1.55:8443", "[fd00::5]:8443"]);
        assert_eq!(ask(found("other", &["192.168.1.56"], "ef01")), None);
        assert_eq!(ask(found("old", &["192.168.1.57"], "")), None);
        let many = vec!["192.168.1.1:1".to_string(), "192.168.1.2:1".into(), "192.168.1.55:8443".into()];
        assert_eq!(in_turn(vec![many, rack]), ["192.168.1.1:1", "192.168.1.55:8443", "192.168.1.2:1", "[fd00::5]:8443"]);
    }

    /// Saved over a VPN, or at the box's cable while this computer is on Wi-Fi: the box announces
    /// only the address of the network it is asked on, and it is still the saved one.
    #[test]
    fn a_box_saved_at_an_address_of_another_network_is_not_new() {
        let f = [found("rack", &["192.168.1.20"], "abcd")];
        for saved in ["10.8.0.2:443", "10.0.0.5", "172.16.4.4:8443", "[fd00::5]:443"] {
            assert_eq!(names(&f, &[(saved, "abcd")]), Vec::<String>::new(), "{saved}");
        }
    }

    #[test]
    fn a_box_on_two_networks_is_one_entry_with_all_its_addresses() {
        let mut out = vec![];
        add(&mut out, found("rack", &["192.168.1.20"], "abcd"));
        add(&mut out, found("rack", &["10.0.0.5"], "abcd"));
        add(&mut out, found("old", &["192.168.1.40"], ""));
        add(&mut out, found("older", &["192.168.1.41"], ""));
        assert_eq!(out.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["rack", "old", "older"]);
        assert_eq!(out[0].ips.len(), 2);
    }

    #[test]
    fn the_ipv4_address_counts_whatever_answer_comes_first() {
        let v6 = Found { address: "[fe80::1]:443".into(), ..found("rack", &["fe80::1"], "abcd") };
        for order in [[v6.clone(), found("rack", &["192.168.1.20"], "abcd")], [found("rack", &["192.168.1.20"], "abcd"), v6]] {
            let mut out = vec![];
            order.into_iter().for_each(|f| add(&mut out, f));
            assert_eq!((out.len(), out[0].address.as_str(), out[0].ips.len()), (1, "192.168.1.20:443", 2));
        }
    }
}
