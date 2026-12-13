//! admin API request bodies and setting validators: errors, never panics (crates/tapkvm-server/src/fuzz.rs).
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| tapkvm_server::fuzz::api_json_bodies(data));
