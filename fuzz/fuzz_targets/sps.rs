//! The SPS reader and writer of the Android app (H.264 from the box): the size and the colours,
//! and the changed SPS for the video hardware. Never panics, and the change keeps the pictures.
//! The SPS of five real encoders are in the target, thus it starts from correct ones.
#![no_main]
use libfuzzer_sys::fuzz_target;

#[allow(dead_code)]
#[path = "../../android/src/sps.rs"]
mod sps;

fuzz_target!(|data: &[u8]| sps::examine(data));
