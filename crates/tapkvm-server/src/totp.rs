//! TOTP (RFC 6238) for admin two-factor (DECISIONS.md D29, D30).
//! HMAC-SHA1, 30-second steps, 6 digits, ±1 step tolerance, replay protection
//! via the last accepted step stored per user. Works fully offline.

use hmac::{Hmac, KeyInit, Mac};
use rand::RngExt;
use sha1::Sha1;

pub const STEP: u64 = 30;
pub const DIGITS: u32 = 6;

pub fn generate_secret() -> String {
    let mut b = [0u8; 20];
    rand::rng().fill(&mut b);
    base32::encode(base32::Alphabet::Rfc4648 { padding: false }, &b)
}

fn decode(secret_b32: &str) -> Option<Vec<u8>> {
    let clean: String = secret_b32.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
    base32::decode(base32::Alphabet::Rfc4648 { padding: false }, &clean)
}

/// HOTP value for a counter, truncated to `digits`.
pub fn hotp(key: &[u8], counter: u64, digits: u32) -> u32 {
    let mut mac = Hmac::<Sha1>::new_from_slice(key).expect("any key length");
    mac.update(&counter.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let off = (h[19] & 0x0f) as usize;
    let bin = ((h[off] as u32 & 0x7f) << 24) | ((h[off + 1] as u32) << 16) | ((h[off + 2] as u32) << 8) | h[off + 3] as u32;
    bin % 10u32.pow(digits)
}

#[cfg(test)]
pub fn code_at(secret_b32: &str, unix: u64) -> Option<String> {
    let key = decode(secret_b32)?;
    Some(format!("{:0width$}", hotp(&key, unix / STEP, DIGITS), width = DIGITS as usize))
}

/// Verify `code`; returns the matched step if valid and newer than `last_step`.
pub fn verify(secret_b32: &str, code: &str, unix: u64, last_step: i64) -> Option<i64> {
    let code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    if code.len() != DIGITS as usize {
        return None;
    }
    let key = decode(secret_b32)?;
    let now = (unix / STEP) as i64;
    for step in [now - 1, now, now + 1] {
        if step <= last_step || step < 0 {
            continue;
        }
        let expect = format!("{:0width$}", hotp(&key, step as u64, DIGITS), width = DIGITS as usize);
        // Constant-time-ish compare.
        if expect.bytes().zip(code.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0 {
            return Some(step);
        }
    }
    None
}

pub fn otpauth_uri(issuer: &str, account: &str, secret_b32: &str) -> String {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect::<String>()
    };
    format!(
        "otpauth://totp/{}:{}?secret={secret_b32}&issuer={}&algorithm=SHA1&digits={DIGITS}&period={STEP}",
        enc(issuer),
        enc(account),
        enc(issuer)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 6238 Appendix B, SHA-1 key "12345678901234567890".
    const KEY: &[u8] = b"12345678901234567890";

    #[test]
    fn rfc6238_vectors() {
        for (t, want) in
            [(59u64, 94287082u32), (1111111109, 7081804), (1111111111, 14050471), (1234567890, 89005924), (2000000000, 69279037)]
        {
            assert_eq!(hotp(KEY, t / 30, 8), want, "t={t}");
        }
    }

    #[test]
    fn verify_window_and_replay() {
        let secret = base32::encode(base32::Alphabet::Rfc4648 { padding: false }, KEY);
        let t = 1_111_111_109u64;
        let code = code_at(&secret, t).unwrap();
        assert_eq!(code, "081804");
        let step = verify(&secret, &code, t, 0).unwrap();
        assert_eq!(verify(&secret, &code, t, step), None, "replay rejected");
        assert!(verify(&secret, &code, t + 30, 0).is_some(), "previous step accepted");
        assert!(verify(&secret, &code, t + 90, 0).is_none(), "too old");
        assert!(verify(&secret, "12345", t, 0).is_none());
        assert!(verify(&secret, "08 18 04", t, 0).is_some(), "spaces ignored");
    }

    #[test]
    fn secrets_and_uri() {
        let s = generate_secret();
        assert_eq!(s.len(), 32);
        assert!(code_at(&s, 0).is_some());
        let u = otpauth_uri("TapKVM pi", "admin", &s);
        assert!(u.starts_with("otpauth://totp/TapKVM%20pi:admin?secret="));
    }
}
