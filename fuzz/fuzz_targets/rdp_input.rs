//! Remote Desktop fast-path input (D65): errors, never panics (crates/tapkvm-server/src/fuzz.rs).
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| tapkvm_server::fuzz::rdp_input(data));
