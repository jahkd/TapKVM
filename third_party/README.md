# Vendored crates (patched)

These are copies of crates.io releases with **only** the changes listed here (DECISIONS.md D213). Everything else is the published source. Search for `TapKVM patch` to find each change.

| Crate | Version | Change | Reason |
|---|---|---|---|
| `zbus` (MIT) | 5.19.0 | `src/message/fields.rs` and `field_code.rs`: a header field with an unknown code is ignored, and code 0 is an error. `src/message/header.rs`: unknown flags are ignored. `src/connection/socket/unix.rs`: the user name is read from `passwd` and not through the pointer to it, for code scanning. The file `Cargo.lock` is removed (it is not used) | RUSTSEC-2026-0724: one message with an unknown field or flag stops the connection. The correction is only in zbus 6.9.0, and the screen reader support of egui (`accesskit_unix`) needs zbus 5 |

`[patch.crates-io]` in the workspace's `Cargo.toml` selects the copy. The test is `crates/tapkvm-client/tests/dbus.rs`.

`cargo deny` does not compare a copy in this folder with the list of known faults. Read the new advisories for `zbus` 5 before each release: <https://rustsec.org/packages/zbus.html>.

## When to remove the copy

Remove it when `accesskit_unix` uses zbus 6.9.0 or later. `cargo tree -p tapkvm-client -i zbus` shows the version.

1. Delete `third_party/zbus` and the line in `[patch.crates-io]`.
2. Set the new version in `[target.'cfg(target_os = "linux")'.dev-dependencies]` of `crates/tapkvm-client/Cargo.toml`.
3. Run `cargo update -p zbus`, then `scripts/check.sh`.
