//! What the viewers read from a stream: the size, and the change for low delay.
//! Never panics, and only parameter sets change.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tapkvm_proto::h264::{Reader, info, low_delay, nals};

fuzz_target!(|data: &[u8]| {
    let said = info(data);
    for r in nals(data) {
        assert!(r.start <= r.end && r.end <= data.len());
    }
    for reader in [Reader::Standard, Reader::OpenH264] {
        let new = low_delay(data, reader);
        if let (Some(a), Some(b)) = (said, info(&new)) {
            assert_eq!((a.width, a.height, a.level, a.full_range), (b.width, b.height, b.level, b.full_range));
        }
    }
});
