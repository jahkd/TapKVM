//! The server's streaming H.264 Annex-B parser (encoder stdout → access units).
//! Never panics, and the output does not depend on how the pipe splits the input.
#![no_main]
use libfuzzer_sys::fuzz_target;

#[allow(dead_code)]
#[path = "../../crates/tapkvm-server/src/annexb.rs"]
mod annexb;

fuzz_target!(|data: &[u8]| {
    let Some((&chunk, data)) = data.split_first() else { return };
    let chunk = 1 + chunk as usize;

    let mut whole = annexb::AnnexBParser::new();
    let mut expected = whole.push(data);
    expected.extend(whole.flush());

    let mut split = annexb::AnnexBParser::new();
    let mut got = Vec::new();
    for c in data.chunks(chunk) {
        got.extend(split.push(c));
    }
    got.extend(split.flush());
    assert_eq!(expected, got, "chunk size {chunk}");

    for au in &expected {
        assert!(au.data.starts_with(&[0, 0, 0, 1]));
        assert!(au.keyframe == au.data.windows(5).any(|w| w[..4] == [0, 0, 0, 1] && w[4] & 0x1f == 5));
    }
});
