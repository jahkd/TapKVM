//! `Control::from_json` (WebSocket text frames, attacker-controlled before auth):
//! never panics, and anything that parses survives a serialise → parse round-trip.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tapkvm_proto::Control;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    if let Ok(c) = Control::from_json(text) {
        let json = c.to_json();
        assert_eq!(Control::from_json(&json).unwrap(), c, "{json}");
    }
});
