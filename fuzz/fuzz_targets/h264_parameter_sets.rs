//! What the viewers read from a stream: the size, and the change for low delay.
//! Never panics, and only parameter sets change.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tapkvm_proto::h264::{Colours, Reader, colours, info, low_delay, nals, with_colours};

fuzz_target!(|data: &[u8]| {
    let said = info(data);
    for r in nals(data) {
        assert!(r.start <= r.end && r.end <= data.len());
    }
    let named = with_colours(data, Colours { full_range: data.len() % 2 == 1, primaries: 1, transfer: 13, matrix: 6 });
    if let (Some(a), Some(b)) = (said, info(&named)) {
        assert_eq!((a.width, a.height, a.level, a.reorder), (b.width, b.height, b.level, b.reorder));
        assert!(colours(&named).is_some());
    }
    for reader in [Reader::Standard, Reader::OpenH264] {
        let new = low_delay(data, reader);
        if let (Some(a), Some(b)) = (said, info(&new)) {
            assert_eq!((a.width, a.height, a.level, a.full_range), (b.width, b.height, b.level, b.full_range));
        }
    }
});
