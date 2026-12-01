//! `FrameHeader::decode` on arbitrary bytes: never panics, and whatever decodes
//! re-encodes to the same bytes (except the reserved byte 5) and decodes again.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tapkvm_proto::{FrameHeader, HEADER_LEN};

fuzz_target!(|data: &[u8]| {
    if let Ok((h, payload)) = FrameHeader::decode(data) {
        assert_eq!(payload.len(), data.len() - HEADER_LEN);
        let again = h.encode(payload);
        assert_eq!(again[..5], data[..5]);
        assert_eq!(again[6..], data[6..]);
        assert_eq!(FrameHeader::decode(&again).unwrap().0, h);
    }
});
