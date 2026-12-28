//! What the apps read from a stream (desktop and Android): the size, the colours, and the
//! changed SPS for low delay. Also the SPS that the server writes with the name of the colours.
//! Never panics, and each change keeps the pictures. The SPS of five real encoders are in
//! `examine`, thus it starts from correct ones.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| tapkvm_proto::h264::examine(data));
