//! Lists the admin types (time servers, time sources, e-mail recipients):
//! one normaliser for every place a list is loaded or saved (item 12), so a
//! repeat is never shown, probed or counted twice.

/// Split saved or typed text into items (commas, spaces, line breaks).
pub fn split(text: &str) -> Vec<String> {
    text.split([',', '\n', ' ', ';']).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

fn dedup_by<S: AsRef<str>>(items: impl IntoIterator<Item = S>, key: impl Fn(&str) -> String) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for s in items {
        let s = s.as_ref().trim();
        if !s.is_empty() && seen.insert(key(s)) {
            out.push(s.to_string());
        }
    }
    out
}

/// E-mail addresses: compared without case (item 13).
pub fn emails<S: AsRef<str>>(items: impl IntoIterator<Item = S>) -> Vec<String> {
    dedup_by(items, |s| s.to_ascii_lowercase())
}

/// A host name (letters, digits and inner hyphens per label), an IPv4 or an
/// IPv6 address (bracketed or not): nothing else.
pub fn valid_host(s: &str) -> bool {
    if s.is_empty() || s.len() > 253 {
        return false;
    }
    let bare = s.strip_prefix('[').and_then(|x| x.strip_suffix(']')).unwrap_or(s);
    if bare.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    !s.contains(['[', ']', ':'])
        && s.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// `host`, `host:port`, `[v6]` or `[v6]:port` with a real host and a port
/// other than 0. The port, if one is given.
pub fn host_port(s: &str) -> Result<Option<u16>, ()> {
    let (host, port) = if let Some(rest) = s.strip_prefix('[') {
        let (h, after) = rest.split_once(']').ok_or(())?;
        match after {
            "" => (h, None),
            p => (h, Some(p.strip_prefix(':').ok_or(())?)),
        }
    } else if s.matches(':').count() == 1 {
        let (h, p) = s.split_once(':').unwrap();
        (h, Some(p))
    } else {
        (s, None)
    };
    if !valid_host(host) {
        return Err(());
    }
    match port {
        None => Ok(None),
        Some(p) => match p.parse::<u16>() {
            Ok(n) if n > 0 => Ok(Some(n)),
            _ => Err(()),
        },
    }
}

/// A URL with one of `schemes` and a real host (user info and the path are
/// not looked at).
pub fn url_has_host(url: &str, schemes: &[&str]) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    if !schemes.contains(&scheme) || url.contains(char::is_whitespace) {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    host_port(hostport).is_ok()
}

/// An address for the audit trail and the log: the scheme, the host and the
/// port. The path, the query and the sign-in part can hold a key, so they are
/// left out (`…`). Text that is not an address is returned as it is.
pub fn shown_address(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else { return url.to_string() };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if host_port(host).is_err() {
        return format!("{scheme}://…");
    }
    let more = !matches!(&rest[authority.len()..], "" | "/");
    format!("{scheme}://{host}{}", if more { "/…" } else { "" })
}

/// Host names and addresses: trimmed, blanks dropped, repeats (any case)
/// dropped, the first one kept, the order kept.
pub fn hosts<S: AsRef<str>>(items: impl IntoIterator<Item = S>) -> Vec<String> {
    dedup_by(items, |s| s.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase())
}

/// URLs: the same, comparing the scheme and host in any case and the path as
/// written (a lone trailing "/" is no path).
pub fn urls<S: AsRef<str>>(items: impl IntoIterator<Item = S>) -> Vec<String> {
    dedup_by(items, |s| {
        let (scheme, rest) = s.split_once("://").unwrap_or(("", s));
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        format!("{}://{}/{}", scheme.to_ascii_lowercase(), host.to_ascii_lowercase(), path.trim_end_matches('/'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_ports_and_urls() {
        assert_eq!(emails(split("a@x, A@x ; b@x")), ["a@x", "b@x"]);
        for ok in ["h", "h.lan:1", "[fd00::1]", "[fd00::1]:8443", "10.0.0.1:514", "fd00::1"] {
            assert!(host_port(ok).is_ok(), "{ok}");
        }
        for bad in ["", ":514", "h:0", "h:x", "[]", "[]:1", "[fd00::1]:0", "a..b", "-a", "h:"] {
            assert!(host_port(bad).is_err(), "{bad}");
        }
        assert!(url_has_host("https://u:p@h.example:8443/x?y", &["https"]));
        assert!(!url_has_host("https://", &["https"]) && !url_has_host("ftp://h", &["https"]));
    }

    #[test]
    fn repeats_blanks_and_case() {
        assert_eq!(hosts(split("ntp.lan NTP.lan 10.0.0.1, ,ntp.lan")), ["ntp.lan", "10.0.0.1"]);
        assert_eq!(hosts(["fe80::1", "[fe80::1]"]), ["fe80::1"]);
        assert_eq!(urls(split("https://a.example,https://a.example, https://A.example/")), ["https://a.example"]);
        assert_eq!(
            urls(["https://a.example/x", "https://a.example/X", "https://a.example/x/"]),
            ["https://a.example/x", "https://a.example/X"]
        );
    }

    /// For random lists with repeats, mixed case, blanks and spaces: once is
    /// enough (idempotent), nothing twice, nothing invented, order kept, and
    /// a list appended to itself normalises to the same.
    #[test]
    fn normalising_properties_for_random_lists() {
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut r = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        let pool = [
            "ntp.lan",
            "NTP.LAN",
            " 10.0.0.1",
            "",
            "  ",
            "pool.ntp.org",
            "https://a.example",
            "https://A.EXAMPLE/",
            "https://a.example/p",
            "fe80::1",
            "[fe80::1]",
        ];
        for _ in 0..5000 {
            let n = r(12) as usize;
            let input: Vec<String> = (0..n).map(|_| pool[r(pool.len() as u64) as usize].to_string()).collect();
            let fs: [fn(Vec<String>) -> Vec<String>; 2] = [|v| hosts(v), |v| urls(v)];
            for f in fs {
                let once = f(input.clone());
                assert_eq!(f(once.clone()), once, "idempotent: {input:?}");
                let doubled: Vec<String> = input.iter().chain(once.iter()).cloned().collect();
                assert_eq!(f(doubled), once, "appended again: {input:?}");
                // A subsequence of the (trimmed) input.
                let trimmed: Vec<&str> = input.iter().map(|s| s.trim()).collect();
                let mut at = 0;
                for o in &once {
                    let pos = trimmed[at..].iter().position(|s| s == o).unwrap_or_else(|| panic!("{o} invented from {input:?}"));
                    at += pos + 1;
                }
            }
        }
    }
}
