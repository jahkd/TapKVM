# Vendored crates (patched)

Copies of crates.io releases with **only** the changes listed here
(DECISIONS.md D65). Everything else is byte-for-byte the published source.
Licences: MIT OR Apache-2.0 (see each crate's LICENSE files).

| Crate | Version | Change | Why |
|---|---|---|---|
| `ironrdp-server` | 0.13.0 | `tokio-rustls`: `default-features = false`, features `ring`, `tls12`, `logging` | the default pulls in **aws-lc** (C, slow AES on ARMv6, and with two providers rustls can't pick one by itself). TapKVM uses `ring` everywhere |
| `ironrdp-connector` | 0.10.0 | `sspi`: `default-features = false` (no `scard`, no `aws-lc-rs`); the client-side smart-card branch in `src/credssp.rs` returns an error; two now-unused imports removed, two helpers `#[allow(dead_code)]`; one `#[expect]` → `#[allow]` (upstream workspace lint) | drops the smart-card C libraries (winscard, cryptoki, zlib). TapKVM is an RDP **server** in TLS mode and checks passwords itself, so client smart-card sign-in is never used |
| `ironrdp-pdu` | 0.9.0 | `src/input/fast_path.rs`: the fast-path input header's data length uses `checked_sub` and returns a decode error when the stated length is shorter than the header (D137) | found by TapKVM's fuzz test: an app's crafted input packet underflowed it (a panic with overflow checks on; wrapped, then rejected, in release builds) |

Wired in with `[patch.crates-io]` in the workspace `Cargo.toml`.

## Updating

1. `cargo update -p ironrdp-server` (or bump the version in `crates/tapkvm-server/Cargo.toml`) to see the new upstream version.
2. Copy the new release from `$CARGO_HOME/registry/src/*/ironrdp-*-<version>` over the folder here.
3. Re-apply the changes above (search for `TapKVM patch`).
4. `scripts/check.sh` and `cargo tree -p tapkvm-server -i aws-lc-rs` (must find nothing).
