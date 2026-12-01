//! The server's streaming Ogg demuxer (opusenc ! oggmux stdout → Opus packets).
//! Never panics, and the output does not depend on how the pipe splits the input.
#![no_main]
use libfuzzer_sys::fuzz_target;

#[allow(dead_code)]
#[path = "../../crates/tapkvm-server/src/ogg.rs"]
mod ogg;

fuzz_target!(|data: &[u8]| {
    let Some((&chunk, data)) = data.split_first() else { return };
    let chunk = 1 + chunk as usize;

    let expected = ogg::OggParser::new().push(data);
    let mut split = ogg::OggParser::new();
    let got: Vec<_> = data.chunks(chunk).flat_map(|c| split.push(c)).collect();
    assert_eq!(expected, got, "chunk size {chunk}");
    for ev in &expected {
        if let ogg::OggEvent::Packet(p) = ev {
            assert!(!p.is_empty());
        }
    }
});
