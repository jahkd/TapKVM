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
