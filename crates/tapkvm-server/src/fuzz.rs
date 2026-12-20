//! Entry points for the coverage-guided fuzz targets (fuzz/, cargo-fuzz) and
//! a seeded random-input run in the normal tests: every parser that reads
//! bytes from the network, a file or a serial adapter must answer bad input
//! with an error, never a panic (release builds use `panic = "abort"`, so a
//! panic stops the whole server).
//!
//! Each function takes arbitrary bytes and returns nothing: the only failure
//! is a panic (or an assertion here about what the parser promised).

use std::io::Cursor;

/// VNC: client messages after sign-in (D128), then what the server does with
/// them: a pixel format it accepts must be fillable, key and pointer events map.
pub fn vnc_client_messages(data: &[u8]) {
    #[cfg(feature = "vnc")]
    {
        use crate::vnc::FromApp;
        let rt = tokio::runtime::Builder::new_current_thread().build().expect("runtime");
        rt.block_on(async {
            let mut r = data;
            for _ in 0..256 {
                match crate::vnc::read_message(&mut r).await {
                    Ok(Some(FromApp::PixelFormat(pf))) => crate::vnc::fuzz_pixel_format(&pf),
                    Ok(Some(FromApp::Key { keysym, .. })) => {
                        let _ = crate::vnc::keysym_to_code(keysym);
                    }
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => break,
                }
            }
        });
    }
    #[cfg(not(feature = "vnc"))]
    let _ = data;
}

/// RTSP (D43): requests and interleaved packets as a client sends them, split
/// anywhere; then the headers TapKVM reads from them.
pub fn rtsp_request_and_interleaved(data: &[u8]) {
    let Some((&split, data)) = data.split_first() else { return };
    let mut buf = Vec::new();
    let mut whole = Vec::new();
    let step = 1 + split as usize;
    let outcome = |buf: &mut Vec<u8>, seen: &mut Vec<String>| loop {
        match crate::rtsp::next_input(buf) {
            Ok(Some(crate::rtsp::Input::Request(r))) => {
                let _ = crate::rtsp::uri_path(&r.uri);
                let _ = crate::rtsp::track_of(&r.uri);
                if let Some(t) = r.header("Transport") {
                    let _ = crate::rtsp::choose_transport(t, 0);
                    let _ = crate::rtsp::interleaved(t);
                }
                if let Some(a) = r.header("Authorization")
                    && let Some(p) = crate::rtsp::parse_digest(a)
                {
                    let _ = crate::rtsp::verify_digest(&p, &r.method, "00");
                    if let Some(n) = p.get("nonce") {
                        let _ = crate::rtsp::check_nonce(&[7; 32], n, 1_800_000_000, "10.0.0.1");
                    }
                }
                seen.push(format!("{} {}", r.method, r.uri));
            }
            Ok(Some(crate::rtsp::Input::Data)) => seen.push("data".into()),
            Ok(None) => return true,
            Err(_) => return false,
        }
    };
    // Fed in pieces: the same requests come out as when fed at once.
    let mut seen_split = vec![];
    let mut ok_split = true;
    for c in data.chunks(step) {
        buf.extend_from_slice(c);
        if !outcome(&mut buf, &mut seen_split) {
            ok_split = false;
            break;
        }
    }
    whole.extend_from_slice(data);
    let mut seen_whole = vec![];
    let ok_whole = outcome(&mut whole, &mut seen_whole);
    if ok_split && ok_whole {
        assert_eq!(seen_split, seen_whole, "split at {step}");
    }
}

/// Remote Desktop (D65): fast-path input as the app sends it, decoded by
/// IronRDP, then TapKVM's mapping of keys and pointer positions.
pub fn rdp_input(data: &[u8]) {
    #[cfg(feature = "rdp")]
    {
        use ironrdp_pdu::input::fast_path::{FastPathInput, FastPathInputEvent, KeyboardFlags};
        let Ok(input) = ironrdp_pdu::decode::<FastPathInput>(data) else { return };
        for e in input.input_events() {
            match e {
                FastPathInputEvent::KeyboardEvent(f, code) => {
                    let _ = crate::rdp::scancode_to_code(*code, f.contains(KeyboardFlags::EXTENDED));
                }
                FastPathInputEvent::MouseEvent(m) => {
                    let (x, y) = crate::rdp::normalise(m.x_position, m.y_position, 1280, 1024);
                    assert!((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y), "{x} {y}");
                }
                _ => {}
            }
        }
    }
    #[cfg(not(feature = "rdp"))]
    let _ = data;
}

/// Encrypted backups (D107): the header, and decryption with keys that don't
/// fit: an error, before anything is written.
pub fn backup_header(data: &[u8]) {
    let mut r = Cursor::new(data);
    let _ = crate::backup_crypt::read_header(&mut r);
    let keys = crate::backup_crypt::Keys { device: rand::random(), recovery: None };
    let mut out = Vec::new();
    // No passphrase: the header's key-derivation settings come from the file,
    // and the decryption must refuse before spending memory on them.
    if crate::backup_crypt::decrypt(&mut Cursor::new(data), &mut out, Some(&keys), None).is_err() {
        assert!(out.is_empty(), "nothing written from a backup that does not open");
    }
}

/// Update packages (D90): the signed package reader with this device's keys.
pub fn update_package_header(data: &[u8]) {
    let keys = vec![vec![0u8; 32]];
    // Only a correctly signed package opens; with a zero key nothing does.
    assert!(tapkvm_pkg::open(Cursor::new(data), &keys).is_err(), "a package opened without a valid signature");
}

/// Keyboard/mouse adapters (D134): replies to the "are you there" probe.
pub fn ch9329_reply(data: &[u8]) {
    use crate::kvm::adapter::{Adapter, probe_reply};
    for a in [Adapter::Ch9329, Adapter::Bridge, Adapter::Gadget] {
        if let Some((name, _)) = probe_reply(a, data) {
            assert!(!name.is_empty());
        }
    }
}

/// JSON bodies of the admin API: the request types and the setting
/// validators they feed.
pub fn api_json_bodies(data: &[u8]) {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(data) else { return };
    crate::api::fuzz_bodies(&v);
    if let Some(o) = v.as_object() {
        for (k, val) in o {
            let text = val.as_str().map(String::from).unwrap_or_else(|| val.to_string());
            let _ = crate::config_schema::validate(k, &text);
        }
    }
    let _ = crate::syslog::normalize_target(v.as_str().unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic xorshift: no new dependency, the same inputs every run.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn bytes(&mut self, max: usize) -> Vec<u8> {
            let n = (self.next() as usize) % (max + 1);
            (0..n).map(|_| self.next() as u8).collect()
        }
    }

    /// Random inputs plus mutations of valid ones (flipped, cut, grown).
    fn run(seeds: &[&[u8]], n: usize, f: fn(&[u8])) {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for s in seeds {
            f(s);
            for cut in 0..s.len() {
                f(&s[..cut]);
            }
        }
        for i in 0..n {
            let mut v = if seeds.is_empty() || i % 2 == 0 { rng.bytes(300) } else { seeds[i % seeds.len()].to_vec() };
            if !v.is_empty() {
                for _ in 0..1 + rng.next() % 4 {
                    let at = (rng.next() as usize) % v.len();
                    v[at] ^= 1 << (rng.next() % 8);
                }
            }
            if rng.next().is_multiple_of(5) {
                v.extend(rng.bytes(40));
            }
            f(&v);
        }
    }

    #[test]
    fn vnc_messages_never_panic() {
        let pf = [0u8, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0];
        let enc = [2u8, 0, 0, 2, 0, 0, 0, 16, 0, 0, 0, 0];
        let ptr = [5u8, 1, 0, 10, 0, 20];
        let cut = [6u8, 0, 0, 0, 0xff, 0xff, 0xff, 0xff];
        let zero_max = [0u8, 0, 0, 0, 32, 24, 0, 1, 0, 0, 0, 0, 0, 0, 40, 8, 0, 0, 0, 0];
        run(&[&pf, &enc, &ptr, &cut, &zero_max], 4000, vnc_client_messages);
    }

    #[test]
    fn rtsp_input_never_panics_and_ignores_splits() {
        let req: &[u8] = b"\x05OPTIONS rtsp://h/stream RTSP/1.0\r\nCSeq: 1\r\n\r\n$\x01\x00\x04abcdSETUP rtsp://h/stream/trackID=0 RTSP/1.0\r\nCSeq: 2\r\nTransport: RTP/AVP/TCP;unicast;interleaved=0-1\r\nAuthorization: Digest username=\"a\", nonce=\"ffffffffffffffffffffffffffffffffffff\", response=\"x\"\r\nContent-Length: 3\r\n\r\nxyz";
        let big_len: &[u8] = b"\x00DESCRIBE x RTSP/1.0\r\nContent-Length: 99999999999999999999\r\n\r\n";
        run(&[req, big_len, b"\x02$\xff\xff\xff"], 4000, rtsp_request_and_interleaved);
    }

    #[test]
    fn rdp_input_never_panics() {
        // Fast-path input: header (1 event), then a scancode and a mouse move.
        let key: &[u8] = &[0x04, 0x06, 0x00, 0x1e, 0x00];
        let mouse: &[u8] = &[0x04, 0x09, 0x20, 0x00, 0x08, 0xff, 0xff, 0xff, 0xff];
        run(&[key, mouse], 4000, rdp_input);
    }

    #[test]
    fn backup_headers_never_panic_and_write_nothing_when_refused() {
        run(&[b"TAPKVMBAK1\n{\"v\":1}\n", b"TAPKVMBAK1\n{}"], 2000, backup_header);
    }

    #[test]
    fn update_packages_never_panic() {
        run(&[b"TAPKVMPKG1", b"PK\x03\x04"], 2000, update_package_header);
    }

    #[test]
    fn adapter_replies_never_panic() {
        let ch: &[u8] = &[0x57, 0xAB, 0x00, 0x81, 0x08, 0x30, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
        let br: &[u8] = &[0xA5, 0x5A, 0x81, 0x02, 0x01, 0x01, 0x00];
        run(&[ch, br, &[0x57, 0xAB, 0x00, 0x81, 0xff]], 4000, ch9329_reply);
    }

    #[test]
    fn api_bodies_never_panic() {
        run(
            &[
                br#"{"username":"a","password":"b","role":"admin","groups":[1,2]}"#,
                br#"{"video.edid_profile":"x","power.button_line":"99999","syslog.target":"[::1]:x"}"#,
                br#"{"require_totp":true,"password_min_length":4294967295}"#,
            ],
            2000,
            api_json_bodies,
        );
    }
}
