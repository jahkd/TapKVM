//! Pairing from the box's QR code (docs/PROTOCOL.md, `POST /api/pair`): the
//! admin page shows `tapkvm://pair?host=<host[:port]>&code=<6 digits>&fp=<sha256 hex>`.
//! The fingerprint comes with the code, so the certificate is pinned at once:
//! no fingerprint to compare by eye, and the one-time code goes only to that box.

use super::live;
use super::tls;

/// A pairing code read from the QR code, a link or pasted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairLink {
    /// `host:port`, read as the desktop reads addresses.
    pub host: String,
    /// The one-time code, 6 digits.
    pub code: String,
    /// The box's certificate, SHA-256 in lowercase hex: pinned.
    pub fp: String,
    /// The box's tunnel hostname, when its remote access is on (D176).
    pub tunnel: Option<String>,
}

/// What the box gave this phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paired {
    pub name: String,
    pub token: String,
    pub role: String,
    /// The box's tunnel hostname, when remote access is on (D159).
    pub tunnel: Option<String>,
}

const NOT_A_CODE: &str = "This is not a TapKVM pairing code.";
const NO_HOST: &str = "The pairing code has no box address.";
const BAD_CODE: &str = "The pairing code must be 6 digits.";
const BAD_FP: &str = "The pairing code has no valid certificate fingerprint.";
const LONG_HOST: &str = "The box address in the pairing code is too long.";
/// The longest host name (RFC 1035).
const MAX_HOST: usize = 253;

/// Read a pairing link; the error says, in words, what is wrong with it.
pub fn parse(text: &str) -> Result<PairLink, String> {
    let t = text.trim();
    const PREFIX: &str = "tapkvm://pair?";
    if !t.get(..PREFIX.len()).is_some_and(|p| p.eq_ignore_ascii_case(PREFIX)) {
        return Err(NOT_A_CODE.into());
    }
    let (mut host, mut code, mut fp, mut tunnel) = (None, None, None, None);
    for part in t[PREFIX.len()..].split('&').filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        let slot = match k {
            "host" => &mut host,
            "code" => &mut code,
            "fp" => &mut fp,
            "tunnel" => &mut tunnel,
            _ => continue, // a newer box may add more
        };
        if slot.is_some() {
            return Err(format!("The pairing code names its {k} twice."));
        }
        // A value that is not valid percent-encoding is no value.
        *slot = Some(decode(v).unwrap_or_default());
    }
    let host = host.filter(|h| !h.is_empty() && !h.chars().any(|c| c.is_whitespace() || c.is_control() || "/@?#\\".contains(c)));
    let host = host.ok_or(NO_HOST)?;
    // A host name, then at most ":65535" or the brackets of an IPv6 address.
    if host.len() > MAX_HOST + ":65535".len() + 2 {
        return Err(LONG_HOST.into());
    }
    let host = live::host_port(&host);
    let name = host.rsplit_once(':').map_or(host.as_str(), |(h, _)| h);
    if name.trim_start_matches('[').trim_end_matches(']').len() > MAX_HOST {
        return Err(LONG_HOST.into());
    }
    let code = code.filter(|c| is_code(c)).ok_or(BAD_CODE)?;
    let fp = fp.map(|f| tls::normalize_fp(&f)).filter(|f| f.len() == 64 && f.bytes().all(|b| b.is_ascii_hexdigit())).ok_or(BAD_FP)?;
    // Only a plain hostname is a tunnel; anything else is not used (D176).
    let tunnel = tunnel.and_then(|t| tapkvm_reach::tunnel_host(&t).ok().flatten());
    Ok(PairLink { host, code, fp, tunnel })
}

fn is_code(c: &str) -> bool {
    c.len() == 6 && c.bytes().all(|b| b.is_ascii_digit())
}

/// The link for a typed code and a box whose certificate `fp` the person accepted.
pub fn typed(host: &str, fp: &str, tunnel: Option<String>, code: &str) -> Result<PairLink, String> {
    let code = Some(code.trim()).filter(|c| is_code(c)).ok_or(BAD_CODE)?.to_string();
    Ok(PairLink { host: host.into(), code, fp: tls::normalize_fp(fp), tunnel })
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

/// Whether text looks meant as a pairing link (so a broken one is reported, not
/// taken for a box's address).
pub fn is_link(text: &str) -> bool {
    text.trim().get(..7).is_some_and(|p| p.eq_ignore_ascii_case("tapkvm:"))
}

/// Pair with the box: its name over the pinned certificate, then the code for a device token.
pub fn pair(link: &PairLink, device: &str) -> Result<Paired, String> {
    live::block_on(async {
        let (c, seen) = live::https(Some(&link.fp))?;
        // The box's own address first; when it does not answer, its tunnel, with the same
        // certificate pinned inside it (D176). The code goes only to that certificate.
        let (pinned, _) = tls::client_config(Some(&link.fp));
        tapkvm_reach::route::register(&link.host, link.tunnel.as_deref(), pinned);
        let (at, _) = tapkvm_reach::route::address(&link.host).await;
        let refused = |e: reqwest::Error| match seen.lock().unwrap().clone() {
            Some(other) if other != link.fp => {
                format!("The box's certificate is not the one in the QR code ({}): the code was not sent.", tls::pretty(&other))
            }
            _ => format!("Could not reach {}: {e}", link.host),
        };
        let info: serde_json::Value =
            c.get(format!("https://{at}/api/info")).send().await.map_err(refused)?.json().await.unwrap_or_default();
        let name = info["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&link.host).to_string();
        let body = serde_json::json!({"code": link.code, "device": {"name": device, "platform": crate::app::get().platform()}});
        let r = c.post(format!("https://{at}/api/pair")).json(&body).send().await.map_err(refused)?;
        let status = r.status().as_u16();
        let v: serde_json::Value = r.json().await.unwrap_or_default();
        match (status, v["code"].as_str().unwrap_or("")) {
            (200..=299, _) => {}
            (401, _) => return Err("This pairing code is wrong, used or expired: make a new one on the box's admin page.".into()),
            (403, "totp_enrol_required") => {
                return Err("The box wants an authenticator on this account first: set one up in its admin page.".into());
            }
            (429, _) => return Err("Too many tries: wait 10 minutes, then make a new pairing code.".into()),
            _ => return Err(format!("{} ({status})", v["error"].as_str().unwrap_or("pairing refused"))),
        }
        let token = v["token"].as_str().filter(|t| !t.is_empty()).ok_or("The box sent no token.")?.to_string();
        log::info!("tapkvm: paired (role {})", v["role"].as_str().unwrap_or("?"));
        let tunnel =
            info["tunnel"].as_str().filter(|t| tapkvm_reach::tunnel_url(t).is_some()).map(str::to_string).or_else(|| link.tunnel.clone());
        Ok(Paired { name, token, role: v["role"].as_str().unwrap_or("").to_string(), tunnel })
    })
}

#[cfg(test)]
#[path = "pairing_tests.rs"]
mod tests;

/// A box for the tests of the engine.
#[cfg(test)]
pub(crate) fn tests_box() -> crate::fake_server::Server {
    tests::pair_box()
}
