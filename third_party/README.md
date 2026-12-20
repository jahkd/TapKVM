# Vendored crates (patched)

Copies of crates.io releases with **only** the changes listed here
(DECISIONS.md D65). Everything else is byte-for-byte the published source.
Licences: MIT OR Apache-2.0 (see each crate's LICENSE files).

| Crate | Version | Change | Why |
|---|---|---|---|
| `ironrdp-server` | 0.13.0 | `tokio-rustls`: `default-features = false`, features `ring`, `tls12`, `logging` | the default pulls in **aws-lc** (C, slow AES on ARMv6, and with two providers rustls can't pick one by itself). TapKVM uses `ring` everywhere |
| `ironrdp-connector` | 0.10.0 | `sspi`: `default-features = false` (no `scard`, no `aws-lc-rs`); the client-side smart-card branch in `src/credssp.rs` returns an error; two now-unused imports removed, two helpers `#[allow(dead_code)]`; one `#[expect]` → `#[allow]` (upstream workspace lint); `sspi` 0.24 and `picky` =7.0.0-rc.31 (with `picky-asn1-x509` 0.16) instead of 0.21 and rc.25, with `src/credssp.rs` adapted to their API (`KerberosConfig::new_with_kdc_url`/`new_with_iakerb`, `NegotiateConfig::new`, `buffer_len` returning a `Result`); `src/license_exchange.rs`: the premaster secret buffer starts from random bytes instead of zeros before `rng.fill_bytes` overwrites it (code scanning: hard-coded salt) | drops the smart-card C libraries (winscard, cryptoki, zlib). TapKVM is an RDP **server** in TLS mode and checks passwords itself, so client smart-card sign-in is never used; sspi 0.24 brings `rsa` 0.10.0, which fixes RUSTSEC-2023-0071 (Marvin timing attack) |
| `ironrdp-acceptor` | 0.10.0 | `src/credssp.rs`: `NegotiateConfig::new` and `buffer_len` returning a `Result` (sspi 0.24's API) | it uses sspi through `ironrdp-connector`, which moved to sspi 0.24 for `rsa` 0.10.0 (RUSTSEC-2023-0071) |
| `ironrdp-pdu` | 0.9.0 | `src/input/fast_path.rs`: the fast-path input header's data length uses `checked_sub` and returns a decode error when the stated length is shorter than the header (D137) | found by TapKVM's fuzz test: an app's crafted input packet underflowed it (a panic with overflow checks on; wrapped, then rejected, in release builds) |
| `winit` | 0.30.13 | `src/platform_impl/android/mod.rs`: `MainEvent::Destroy` ends the loop; `src/event_loop.rs`: on Android a new event loop may be built after the previous one ended (D162) | Android's `onDestroy` waits for `android_main` to return, and winit's loop ignored Destroy: every activity restart hung ("isn't responding"), and reopening after Android had destroyed the activity stuck on the splash screen, as a second loop in the same process was refused |
| `eframe` | 0.38.0 | `src/native/glow_integration.rs` `save_and_destroy`: looks the window up with `window_opt` (D162) | on Android the window is gone (Suspended came first) when the loop ends, and `window()` panicked, so the loop could not end cleanly |
| `eframe` | 0.38.0 | `src/native/glow_integration.rs` `keep_keyboard_open`: on Android, the platform output has no IME request, so egui-winit leaves the soft keyboard alone (D166) | egui-winit showed the keyboard on NativeActivity's view, which has no input connection, so the keyboard dropped clipboard text and suggestions. It also hid and showed the keyboard on each tap of a field. The app shows the keyboard on a text view of its own |

Wired in with `[patch.crates-io]` in the workspace `Cargo.toml`.

## Updating

1. `cargo update -p ironrdp-server` (or bump the version in `crates/tapkvm-server/Cargo.toml`) to see the new upstream version.
2. Copy the new release from `$CARGO_HOME/registry/src/*/ironrdp-*-<version>` over the folder here.
3. Re-apply the changes above (search for `TapKVM patch`).
4. `scripts/check.sh` and `cargo tree -p tapkvm-server -i aws-lc-rs` (must find nothing).
