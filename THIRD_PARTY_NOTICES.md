# Third-party notices

TapKVM is MIT-licensed (see `LICENSE`). TapKVM uses and ships the work of
others. This file lists that work with its licences. `cargo xtask notices`
makes this file from `Cargo.lock`. Do not edit it by hand. The CycloneDX SBOM
(`sbom.cdx.json` in each release) also has the exact version and checksum of
each crate.

The crates of the keyboard-bridge firmware are in this file, but not in the
SBOM. Their exact versions and checksums are in
`firmware/tapkvm-hid-bridge/Cargo.lock` and `firmware/tapkvm-hid-starter/Cargo.lock`.

Most crates have the full licence text in their source package (`cargo vendor` or
crates.io). Some only name their licence. If a crate gives a choice of licences,
TapKVM uses it under MIT. The licence texts of the firmware are in the server
release, in `tapkvm-hid-bridge-<version>-licenses.txt`.

## Not Rust crates

| Component | Version | Licence | In TapKVM | Used for |
|---|---|---|---|---|
| Vue (`vue`) | 3.5.48 | MIT | the server program, built from `portal/` (licence text in `/licenses.txt`) | the admin page (D225) |
| Vue Router (`vue-router`) | 5.7.7 | MIT | the server program, built from `portal/` (licence text in `/licenses.txt`) | the addresses of the admin page (D225) |
| xterm.js (`@xterm/xterm`) | 6.0.0 | MIT | the server program, built from `portal/` (licence text in `/licenses.txt`) | the web terminal (D66) |
| xterm.js fit add-on (`@xterm/addon-fit`) | 0.11.0 | MIT | the server program, built from `portal/` (licence text in `/licenses.txt`) | the web terminal (D66) |
| Inter typeface | 4.x (variable) | OFL-1.1 | the server program, built from `portal/` (licence text in `/licenses.txt`) | the admin page's font (D96) |
| Tailwind CSS | 4.3.5 | MIT | the server program, built from `portal/` (licence text in `/licenses.txt`) | the admin page's styles |
| Jetpack Compose, Material 3 and its icons, AndroidX Activity, Lifecycle and Core (Google) | Compose BOM 2026.12.00 (android/gradle/libs.versions.toml) | Apache-2.0 | the Android app's APK | the Android app's screens (D166) |
| Kotlin standard library and kotlinx.coroutines (JetBrains) | Kotlin 2.5.0 | Apache-2.0 | the Android app's APK | the Android app's code (D166) |

## Rust crates (834)

### (MIT OR Apache-2.0) AND ISC (1)

| Crate | Version | From |
|---|---|---|
| `rqrr` | 0.11.0 | crates.io |

### (MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0 (1)

| Crate | Version | From |
|---|---|---|
| `epaint_default_fonts` | 0.38.1 | crates.io |

### (MIT OR Apache-2.0) AND Unicode-3.0 (2)

| Crate | Version | From |
|---|---|---|
| `unicode-ident` | 1.0.27 | crates.io |
| `unicode-properties` | 0.1.5 | crates.io |

### 0BSD OR MIT OR Apache-2.0 (1)

| Crate | Version | From |
|---|---|---|
| `adler2` | 2.0.1 | crates.io |

### Apache-2.0 (18)

| Crate | Version | From |
|---|---|---|
| `ab_glyph` | 0.2.33 | crates.io |
| `ab_glyph_rasterizer` | 0.1.10 | crates.io |
| `accesskit_winit` | 0.34.3 | crates.io |
| `codespan-reporting` | 0.11.1 | crates.io |
| `codespan-reporting` | 0.13.1 | crates.io |
| `cpal` | 0.18.2 | crates.io |
| `gethostname` | 1.1.0 | crates.io |
| `gl_generator` | 0.14.0 | crates.io |
| `glutin` | 0.32.3 | crates.io |
| `glutin_egl_sys` | 0.7.1 | crates.io |
| `glutin_glx_sys` | 0.6.1 | crates.io |
| `glutin_wgl_sys` | 0.6.1 | crates.io |
| `khronos_api` | 3.1.0 | crates.io |
| `owned_ttf_parser` | 0.25.3 | crates.io |
| `spirv` | 0.4.0+sdk-1.4.341.0 | crates.io |
| `sync_wrapper` | 1.0.3 | crates.io |
| `unicode-general-category` | 1.1.0 | crates.io |
| `winit` | 0.30.13 | crates.io |

### Apache-2.0 AND ISC (1)

| Crate | Version | From |
|---|---|---|
| `ring` | 0.17.14 | crates.io |

### Apache-2.0 AND MIT (1)

| Crate | Version | From |
|---|---|---|
| `dpi` | 0.1.2 | crates.io |

### Apache-2.0 OR BSL-1.0 (2)

| Crate | Version | From |
|---|---|---|
| `ryu` | 1.0.23 | crates.io |
| `ryu-js` | 1.0.4 | crates.io |

### Apache-2.0 OR GPL-2.0-only (1)

| Crate | Version | From |
|---|---|---|
| `self_cell` | 1.3.0 | crates.io |

### Apache-2.0 OR ISC OR MIT (3)

| Crate | Version | From |
|---|---|---|
| `hyper-rustls` | 0.27.11 | crates.io |
| `rustls` | 0.23.49 | crates.io |
| `rustls-native-certs` | 0.8.5 | crates.io |

### Apache-2.0 OR MIT (99)

| Crate | Version | From |
|---|---|---|
| `aes-gcm` | 0.10.3 | crates.io |
| `aes-gcm` | 0.11.1 | crates.io |
| `alsa` | 0.11.0 | crates.io |
| `ascii-canvas` | 4.0.0 | crates.io |
| `async-channel` | 2.5.0 | crates.io |
| `async-executor` | 1.14.1 | crates.io |
| `async-io` | 2.7.0 | crates.io |
| `async-lock` | 3.5.0 | crates.io |
| `async-process` | 2.6.0 | crates.io |
| `async-signal` | 0.2.15 | crates.io |
| `async-task` | 4.8.0 | crates.io |
| `atomic-waker` | 1.1.2 | crates.io |
| `atspi` | 0.29.0 | crates.io |
| `atspi-common` | 0.13.0 | crates.io |
| `atspi-proxies` | 0.13.0 | crates.io |
| `autocfg` | 1.5.2 | crates.io |
| `base16ct` | 1.0.0 | crates.io |
| `base64ct` | 1.8.3 | crates.io |
| `bit-set` | 0.10.0 | crates.io |
| `bit-set` | 0.8.0 | crates.io |
| `bit-vec` | 0.8.0 | crates.io |
| `bit-vec` | 0.9.1 | crates.io |
| `blocking` | 1.7.0 | crates.io |
| `cesu8` | 1.1.0 | crates.io |
| `cmov` | 0.5.4 | crates.io |
| `color` | 0.3.3 | crates.io |
| `concurrent-queue` | 2.5.0 | crates.io |
| `const-oid` | 0.10.3 | crates.io |
| `ctutils` | 0.4.9 | crates.io |
| `der` | 0.8.3 | crates.io |
| `ed25519` | 3.0.0 | crates.io |
| `equivalent` | 1.0.3 | crates.io |
| `event-listener` | 5.4.2 | crates.io |
| `event-listener-strategy` | 0.5.4 | crates.io |
| `fastrand` | 2.5.0 | crates.io |
| `fearless_simd` | 1.4.0 | crates.io |
| `fearless_simd_macros` | 0.1.0 | crates.io |
| `filtra` | 0.1.1 | crates.io |
| `filtra_core` | 0.1.1 | crates.io |
| `filtra_kernels` | 0.1.1 | crates.io |
| `filtra_types` | 0.1.1 | crates.io |
| `flume` | 0.12.0 | crates.io |
| `fnv` | 1.0.7 | crates.io |
| `fontique` | 0.13.0 | crates.io |
| `futures-lite` | 2.7.0 | crates.io |
| `ghash` | 0.5.1 | crates.io |
| `ghash` | 0.6.0 | crates.io |
| `glifo` | 0.5.0 | crates.io |
| `idna_adapter` | 1.2.2 | crates.io |
| `indexmap` | 2.15.0 | crates.io |
| `keccak` | 0.1.6 | crates.io |
| `keccak` | 0.2.4 | crates.io |
| `kurbo` | 0.13.2 | crates.io |
| `lalrpop` | 0.22.2 | crates.io |
| `lalrpop-util` | 0.22.2 | crates.io |
| `linebender_resource_handle` | 0.1.1 | crates.io |
| `mdns-sd` | 0.22.1 | crates.io |
| `ml-dsa` | 0.1.3 | crates.io |
| `module-lattice` | 0.2.7 | crates.io |
| `nohash-hasher` | 0.2.0 | crates.io |
| `parking` | 2.2.1 | crates.io |
| `parlance` | 0.1.2 | crates.io |
| `pem-rfc7468` | 1.0.0 | crates.io |
| `peniko` | 0.6.1 | crates.io |
| `phc` | 0.6.1 | crates.io |
| `pin-project` | 1.2.0 | crates.io |
| `pin-project-internal` | 1.2.0 | crates.io |
| `pin-project-lite` | 0.2.19 | crates.io |
| `pkcs8` | 0.11.0 | crates.io |
| `polling` | 3.12.0 | crates.io |
| `pollster` | 0.3.0 | crates.io |
| `poly1305` | 0.9.1 | crates.io |
| `polyval` | 0.6.2 | crates.io |
| `polyval` | 0.7.3 | crates.io |
| `portable-atomic` | 1.15.0 | crates.io |
| `portable-atomic-util` | 0.2.8 | crates.io |
| `resvg` | 0.51.0 | crates.io |
| `rustc-hash` | 1.1.0 | crates.io |
| `rustc-hash` | 2.1.5 | crates.io |
| `sec1` | 0.8.1 | crates.io |
| `signature` | 3.0.0 | crates.io |
| `simd_cesu8` | 1.2.1 | crates.io |
| `simplecss` | 0.2.2 | crates.io |
| `spki` | 0.8.1 | crates.io |
| `ssh-cipher` | 0.4.0 | crates.io |
| `ssh-derive` | 0.4.2 | crates.io |
| `ssh-encoding` | 0.4.2 | crates.io |
| `ssh-key` | 0.7.1 | crates.io |
| `svgtypes` | 0.16.2 | crates.io |
| `usvg` | 0.51.0 | crates.io |
| `utf16_iter` | 1.1.0 | crates.io |
| `utf8_iter` | 1.1.0 | crates.io |
| `utf8parse` | 0.2.2 | crates.io |
| `utf_types` | 1.0.0 | crates.io |
| `uuid` | 1.29.3 | crates.io |
| `vello_common` | 0.4.0 | crates.io |
| `vello_cpu` | 0.4.0 | crates.io |
| `write16` | 1.0.0 | crates.io |
| `zeroize` | 1.9.2 | crates.io |

### Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT (7)

| Crate | Version | From |
|---|---|---|
| `linux-raw-sys` | 0.12.1 | crates.io |
| `linux-raw-sys` | 0.4.15 | crates.io |
| `rustix` | 0.38.44 | crates.io |
| `rustix` | 1.1.7 | crates.io |
| `wasi` | 0.11.1+wasi-snapshot-preview1 | crates.io |
| `wasip2` | 1.0.4+wasi-0.2.12 | crates.io |
| `wit-bindgen` | 0.57.1 | crates.io |

### BSD-2-Clause (3)

| Crate | Version | From |
|---|---|---|
| `arrayref` | 0.3.9 | crates.io |
| `openh264` | 0.9.10 | crates.io |
| `openh264-sys2` | 0.9.10 | crates.io |

### BSD-2-Clause OR Apache-2.0 OR MIT (2)

| Crate | Version | From |
|---|---|---|
| `zerocopy` | 0.8.66 | crates.io |
| `zerocopy-derive` | 0.8.66 | crates.io |

### BSD-2-Clause OR MIT OR Apache-2.0 (1)

| Crate | Version | From |
|---|---|---|
| `mach2` | 0.6.0 | crates.io |

### BSD-3-Clause (10)

| Crate | Version | From |
|---|---|---|
| `curve25519-dalek` | 5.1.0 | crates.io |
| `ed25519-dalek` | 3.0.0 | crates.io |
| `rp2040-boot2` | 0.3.0 | crates.io |
| `rp2040-pac` | 0.6.0 | crates.io |
| `rp235x-pac` | 0.2.0 | crates.io |
| `subtle` | 2.6.1 | crates.io |
| `tiny-skia` | 0.11.4 | crates.io |
| `tiny-skia` | 0.12.0 | crates.io |
| `tiny-skia-path` | 0.11.4 | crates.io |
| `tiny-skia-path` | 0.12.0 | crates.io |

### BSD-3-Clause OR Apache-2.0 (2)

| Crate | Version | From |
|---|---|---|
| `moxcms` | 0.8.2 | crates.io |
| `pxfm` | 0.2.2 | crates.io |

### BSD-3-Clause OR MIT OR Apache-2.0 (2)

| Crate | Version | From |
|---|---|---|
| `num_enum` | 0.7.6 | crates.io |
| `num_enum_derive` | 0.7.6 | crates.io |

### BSL-1.0 (2)

| Crate | Version | From |
|---|---|---|
| `clipboard-win` | 5.5.0 | crates.io |
| `error-code` | 3.4.0 | crates.io |

### CDLA-Permissive-2.0 (2)

| Crate | Version | From |
|---|---|---|
| `webpki-root-certs` | 1.0.12 | crates.io |
| `webpki-roots` | 1.0.12 | crates.io |

### ISC (5)

| Crate | Version | From |
|---|---|---|
| `libloading` | 0.8.9 | crates.io |
| `riscv` | 0.11.1 | crates.io |
| `riscv-rt` | 0.12.2 | crates.io |
| `rustls-webpki` | 0.103.17 | crates.io |
| `untrusted` | 0.9.0 | crates.io |

### MIT (171)

| Crate | Version | From |
|---|---|---|
| `aligned-vec` | 0.6.4 | crates.io |
| `alsa-sys` | 0.4.0 | crates.io |
| `async-stream` | 0.3.6 | crates.io |
| `async-stream-impl` | 0.3.6 | crates.io |
| `axum` | 0.8.9 | crates.io |
| `axum-core` | 0.5.6 | crates.io |
| `axum-macros` | 0.5.1 | crates.io |
| `axum-server` | 0.9.2 | crates.io |
| `block2` | 0.5.1 | crates.io |
| `block2` | 0.6.2 | crates.io |
| `bytes` | 1.12.2 | crates.io |
| `calloop` | 0.13.0 | crates.io |
| `calloop` | 0.14.5 | crates.io |
| `calloop-wayland-source` | 0.3.0 | crates.io |
| `calloop-wayland-source` | 0.4.2 | crates.io |
| `cfg_aliases` | 0.2.2 | crates.io |
| `combine` | 4.6.10 | crates.io |
| `cow-utils` | 0.1.3 | crates.io |
| `crc-any` | 2.5.1 | crates.io |
| `crunchy` | 0.2.4 | crates.io |
| `dashmap` | 6.2.1 | crates.io |
| `data-encoding` | 2.11.1 | crates.io |
| `debug-helper` | 0.3.14 | crates.io |
| `dispatch` | 0.2.0 | crates.io |
| `dlib` | 0.5.3 | crates.io |
| `endi` | 1.1.1 | crates.io |
| `equator` | 0.4.2 | crates.io |
| `equator-macro` | 0.4.2 | crates.io |
| `fax` | 0.2.7 | crates.io |
| `float-cmp` | 0.9.0 | crates.io |
| `frunk` | 0.4.4 | crates.io |
| `frunk_core` | 0.4.4 | crates.io |
| `frunk_core` | 0.5.0 | crates.io |
| `frunk_derives` | 0.4.4 | crates.io |
| `frunk_proc_macro_helpers` | 0.1.5 | crates.io |
| `generic-array` | 0.14.7 | crates.io |
| `glutin-winit` | 0.5.0 | crates.io |
| `gpu-video` | 0.5.0 | crates.io |
| `h2` | 0.4.21 | crates.io |
| `harfrust` | 0.15.0 | crates.io |
| `hex-slice` | 0.1.4 | crates.io |
| `http-body` | 1.1.0 | crates.io |
| `http-body-util` | 0.1.5 | crates.io |
| `hyper` | 1.13.1 | crates.io |
| `hyper-util` | 0.1.22 | crates.io |
| `imagesize` | 0.15.0 | crates.io |
| `libm` | 0.2.16 | crates.io |
| `libredox` | 0.1.25 | crates.io |
| `libsqlite3-sys` | 0.40.0 | crates.io |
| `lru` | 0.18.5 | crates.io |
| `matchers` | 0.2.0 | crates.io |
| `memoffset` | 0.9.1 | crates.io |
| `mime_guess` | 2.0.5 | crates.io |
| `mio` | 1.2.6 | crates.io |
| `new_debug_unreachable` | 1.0.6 | crates.io |
| `nom` | 7.1.3 | crates.io |
| `nom` | 8.0.0 | crates.io |
| `nu-ansi-term` | 0.50.3 | crates.io |
| `objc-sys` | 0.3.5 | crates.io |
| `objc2` | 0.5.3 | crates.io |
| `objc2` | 0.6.5 | crates.io |
| `objc2-app-kit` | 0.2.2 | crates.io |
| `objc2-cloud-kit` | 0.2.2 | crates.io |
| `objc2-contacts` | 0.2.2 | crates.io |
| `objc2-core-data` | 0.2.2 | crates.io |
| `objc2-core-image` | 0.2.2 | crates.io |
| `objc2-core-location` | 0.2.2 | crates.io |
| `objc2-encode` | 4.1.0 | crates.io |
| `objc2-foundation` | 0.2.2 | crates.io |
| `objc2-foundation` | 0.3.2 | crates.io |
| `objc2-link-presentation` | 0.2.2 | crates.io |
| `objc2-metal` | 0.2.2 | crates.io |
| `objc2-quartz-core` | 0.2.2 | crates.io |
| `objc2-symbols` | 0.2.2 | crates.io |
| `objc2-ui-kit` | 0.2.2 | crates.io |
| `objc2-uniform-type-identifiers` | 0.2.2 | crates.io |
| `objc2-user-notifications` | 0.2.2 | crates.io |
| `orbclient` | 0.3.55 | crates.io |
| `ordered-float` | 5.5.1 | crates.io |
| `os_pipe` | 1.2.4 | crates.io |
| `pem` | 4.0.1 | crates.io |
| `phf` | 0.14.0 | crates.io |
| `phf_generator` | 0.14.0 | crates.io |
| `phf_macros` | 0.14.0 | crates.io |
| `phf_shared` | 0.11.3 | crates.io |
| `phf_shared` | 0.14.0 | crates.io |
| `pico-args` | 0.5.0 | crates.io |
| `pio` | 0.3.0 | crates.io |
| `pio-core` | 0.3.0 | crates.io |
| `pio-parser` | 0.3.0 | crates.io |
| `pio-proc` | 0.3.0 | crates.io |
| `precomputed-hash` | 0.1.1 | crates.io |
| `quick-xml` | 0.41.0 | crates.io |
| `redox_syscall` | 0.4.1 | crates.io |
| `redox_syscall` | 0.5.18 | crates.io |
| `redox_syscall` | 0.9.5 | crates.io |
| `redox_users` | 0.5.3 | crates.io |
| `rgb` | 0.8.53 | crates.io |
| `rsqlite-vfs` | 0.2.0 | crates.io |
| `rusqlite` | 0.43.0 | crates.io |
| `rust-embed` | 8.14.0 | crates.io |
| `rust-embed-impl` | 8.14.0 | crates.io |
| `rust-embed-utils` | 8.14.0 | crates.io |
| `schannel` | 0.1.31 | crates.io |
| `sctk-adwaita` | 0.10.1 | crates.io |
| `sharded-slab` | 0.1.7 | crates.io |
| `simd-adler32` | 0.3.10 | crates.io |
| `slab` | 0.4.12 | crates.io |
| `smithay-client-toolkit` | 0.19.2 | crates.io |
| `smithay-client-toolkit` | 0.20.0 | crates.io |
| `smithay-clipboard` | 0.7.3 | crates.io |
| `socket-pktinfo` | 0.4.3 | crates.io |
| `spin` | 0.9.9 | crates.io |
| `sqlite-wasm-rs` | 0.6.3 | crates.io |
| `strict-num` | 0.1.1 | crates.io |
| `strsim` | 0.11.1 | crates.io |
| `strum` | 0.28.0 | crates.io |
| `strum_macros` | 0.28.0 | crates.io |
| `synstructure` | 0.13.2 | crates.io |
| `synstructure` | 0.14.0 | crates.io |
| `tap` | 1.0.1 | crates.io |
| `tiff` | 0.11.3 | crates.io |
| `tokio` | 1.55.0 | crates.io |
| `tokio-macros` | 2.7.2 | crates.io |
| `tokio-tungstenite` | 0.29.0 | crates.io |
| `tokio-tungstenite` | 0.30.0 | crates.io |
| `tokio-util` | 0.7.20 | crates.io |
| `tower` | 0.5.3 | crates.io |
| `tower-http` | 0.6.11 | crates.io |
| `tower-layer` | 0.3.3 | crates.io |
| `tower-service` | 0.3.3 | crates.io |
| `tracing` | 0.1.45 | crates.io |
| `tracing-attributes` | 0.1.32 | crates.io |
| `tracing-core` | 0.1.37 | crates.io |
| `tracing-log` | 0.2.0 | crates.io |
| `tracing-subscriber` | 0.3.24 | crates.io |
| `tree_magic_mini` | 3.2.2 | crates.io |
| `try-lock` | 0.2.5 | crates.io |
| `uds_windows` | 1.2.1 | crates.io |
| `usb-device` | 0.3.3 | crates.io |
| `valuable` | 0.1.1 | crates.io |
| `void` | 1.0.2 | crates.io |
| `want` | 0.3.2 | crates.io |
| `wayland-backend` | 0.3.17 | crates.io |
| `wayland-client` | 0.31.15 | crates.io |
| `wayland-csd-frame` | 0.3.0 | crates.io |
| `wayland-cursor` | 0.31.14 | crates.io |
| `wayland-protocols` | 0.32.13 | crates.io |
| `wayland-protocols-experimental` | 20250721.0.1 | crates.io |
| `wayland-protocols-misc` | 0.3.12 | crates.io |
| `wayland-protocols-plasma` | 0.3.12 | crates.io |
| `wayland-protocols-wlr` | 0.3.12 | crates.io |
| `wayland-scanner` | 0.31.11 | crates.io |
| `wayland-sys` | 0.31.11 | crates.io |
| `winnow` | 1.0.5 | crates.io |
| `x11-dl` | 2.21.0 | crates.io |
| `xcursor` | 0.3.12 | crates.io |
| `xkbcommon-dl` | 0.4.2 | crates.io |
| `xml-rs` | 0.8.29 | crates.io |
| `yeslogic-fontconfig-sys` | 6.0.2 | crates.io |
| `zbus` | 5.19.0 | patched copy in the repository |
| `zbus-lockstep` | 0.5.2 | crates.io |
| `zbus-lockstep-macros` | 0.5.2 | crates.io |
| `zbus_macros` | 5.19.0 | crates.io |
| `zbus_names` | 4.3.5 | crates.io |
| `zbus_xml` | 5.2.1 | crates.io |
| `zcheapstr` | 1.4.0 | crates.io |
| `zmij` | 1.0.23 | crates.io |
| `zvariant` | 5.15.2 | crates.io |
| `zvariant_derive` | 5.15.1 | crates.io |
| `zvariant_utils` | 4.2.1 | crates.io |

### MIT AND BSD-3-Clause (1)

| Crate | Version | From |
|---|---|---|
| `matchit` | 0.8.4 | crates.io |

### MIT OR Apache-2.0 (424)

| Crate | Version | From |
|---|---|---|
| `accesskit` | 0.25.2 | crates.io |
| `accesskit_atspi_common` | 0.21.2 | crates.io |
| `accesskit_consumer` | 0.39.3 | crates.io |
| `accesskit_ios` | 0.3.0 | crates.io |
| `accesskit_macos` | 0.27.3 | crates.io |
| `accesskit_unix` | 0.24.2 | crates.io |
| `accesskit_windows` | 0.35.3 | crates.io |
| `aead` | 0.5.2 | crates.io |
| `aead` | 0.6.1 | crates.io |
| `aes` | 0.8.4 | crates.io |
| `aes` | 0.9.4 | crates.io |
| `ahash` | 0.8.17 | crates.io |
| `allocator-api2` | 0.2.22 | crates.io |
| `android-activity` | 0.6.2 | crates.io |
| `android_log-sys` | 0.3.2 | crates.io |
| `android_logger` | 0.15.1 | crates.io |
| `android_system_properties` | 0.1.7 | crates.io |
| `anstream` | 1.0.1 | crates.io |
| `anstyle` | 1.0.15 | crates.io |
| `anstyle-parse` | 1.0.1 | crates.io |
| `anstyle-query` | 1.1.6 | crates.io |
| `anstyle-wincon` | 3.0.12 | crates.io |
| `anyhow` | 1.0.105 | crates.io |
| `arboard` | 3.7.0 | crates.io |
| `arc-swap` | 1.9.5 | crates.io |
| `argon2` | 0.6.0 | crates.io |
| `arrayvec` | 0.7.9 | crates.io |
| `as-raw-xcb-connection` | 1.0.1 | crates.io |
| `ash` | 0.38.0+1.3.281 | crates.io |
| `asn1-rs` | 0.7.2 | crates.io |
| `asn1-rs-derive` | 0.6.0 | crates.io |
| `asn1-rs-impl` | 0.2.0 | crates.io |
| `async-broadcast` | 0.7.2 | crates.io |
| `async-recursion` | 1.2.0 | crates.io |
| `async-trait` | 0.1.92 | crates.io |
| `bare-metal` | 0.2.5 | crates.io |
| `base32` | 0.5.1 | crates.io |
| `base64` | 0.22.1 | crates.io |
| `base64` | 0.23.1 | crates.io |
| `bcrypt-pbkdf` | 0.11.0 | crates.io |
| `bitfield` | 0.13.2 | crates.io |
| `bitfield` | 0.14.0 | crates.io |
| `bitfield` | 0.19.5 | crates.io |
| `bitfield-macros` | 0.19.5 | crates.io |
| `bitflags` | 1.3.2 | crates.io |
| `bitflags` | 2.13.2 | crates.io |
| `bitstream-io` | 2.6.0 | crates.io |
| `blake2` | 0.11.0 | crates.io |
| `block-buffer` | 0.10.4 | crates.io |
| `block-buffer` | 0.12.3 | crates.io |
| `blowfish` | 0.10.0 | crates.io |
| `bstr` | 1.14.0 | crates.io |
| `bumpalo` | 3.20.4 | crates.io |
| `cc` | 1.15.0 | crates.io |
| `cfg-if` | 1.0.5 | crates.io |
| `cgl` | 0.3.2 | crates.io |
| `chacha20` | 0.10.2 | crates.io |
| `cipher` | 0.4.4 | crates.io |
| `cipher` | 0.5.3 | crates.io |
| `clap` | 4.6.10 | crates.io |
| `clap_builder` | 4.6.10 | crates.io |
| `clap_derive` | 4.6.9 | crates.io |
| `clap_lex` | 1.1.2 | crates.io |
| `colorchoice` | 1.0.6 | crates.io |
| `core-foundation` | 0.10.1 | crates.io |
| `core-foundation` | 0.9.4 | crates.io |
| `core-foundation-sys` | 0.8.7 | crates.io |
| `core-graphics` | 0.23.2 | crates.io |
| `core-graphics-types` | 0.1.3 | crates.io |
| `coreaudio-rs` | 0.14.2 | crates.io |
| `cortex-m` | 0.7.10 | crates.io |
| `cortex-m-macros` | 0.7.8 | crates.io |
| `cortex-m-rt` | 0.7.7 | crates.io |
| `cortex-m-rt-macros` | 0.7.7 | crates.io |
| `cpubits` | 0.1.1 | crates.io |
| `cpufeatures` | 0.2.17 | crates.io |
| `cpufeatures` | 0.3.2 | crates.io |
| `crc32fast` | 1.5.6 | crates.io |
| `critical-section` | 1.2.0 | crates.io |
| `crossbeam-utils` | 0.8.23 | crates.io |
| `crypto-common` | 0.1.7 | crates.io |
| `crypto-common` | 0.2.2 | crates.io |
| `ctr` | 0.10.1 | crates.io |
| `ctr` | 0.9.2 | crates.io |
| `curve25519-dalek-derive` | 0.1.1 | crates.io |
| `dasp_sample` | 0.11.0 | crates.io |
| `data-url` | 0.3.2 | crates.io |
| `der-parser` | 10.0.0 | crates.io |
| `deranged` | 0.5.9 | crates.io |
| `des` | 0.9.0 | crates.io |
| `digest` | 0.10.7 | crates.io |
| `digest` | 0.11.3 | crates.io |
| `dirs` | 6.0.0 | crates.io |
| `dirs` | 7.0.0 | crates.io |
| `dirs-sys` | 0.5.0 | crates.io |
| `displaydoc` | 0.2.7 | crates.io |
| `document-features` | 0.2.12 | crates.io |
| `downcast-rs` | 1.2.1 | crates.io |
| `dynify` | 0.1.2 | crates.io |
| `dynify-macros` | 0.1.2 | crates.io |
| `ecolor` | 0.38.1 | crates.io |
| `eframe` | 0.38.1 | crates.io |
| `egui` | 0.38.1 | crates.io |
| `egui-wgpu` | 0.38.1 | crates.io |
| `egui-winit` | 0.38.1 | crates.io |
| `egui_glow` | 0.38.1 | crates.io |
| `egui_system_font_provider` | 0.38.1 | crates.io |
| `either` | 1.19.0 | crates.io |
| `emath` | 0.38.1 | crates.io |
| `embedded-dma` | 0.2.0 | crates.io |
| `embedded-hal` | 0.2.7 | crates.io |
| `embedded-hal` | 1.0.0 | crates.io |
| `embedded-hal-async` | 1.0.0 | crates.io |
| `embedded-hal-nb` | 1.0.0 | crates.io |
| `embedded-io` | 0.7.1 | crates.io |
| `ena` | 0.14.4 | crates.io |
| `enumflags2` | 0.7.12 | crates.io |
| `enumflags2_derive` | 0.7.12 | crates.io |
| `env_filter` | 0.1.4 | crates.io |
| `epaint` | 0.38.1 | crates.io |
| `errno` | 0.3.15 | crates.io |
| `euclid` | 0.22.14 | crates.io |
| `fallible-iterator` | 0.3.0 | crates.io |
| `fallible-streaming-iterator` | 0.1.9 | crates.io |
| `fast-float2` | 0.2.4 | crates.io |
| `fdeflate` | 0.3.7 | crates.io |
| `find-msvc-tools` | 0.1.18 | crates.io |
| `fixedbitset` | 0.5.9 | crates.io |
| `flate2` | 1.1.11 | crates.io |
| `font-types` | 0.12.7 | crates.io |
| `foreign-types` | 0.5.0 | crates.io |
| `foreign-types-macros` | 0.2.4 | crates.io |
| `foreign-types-shared` | 0.3.1 | crates.io |
| `form_urlencoded` | 1.2.3 | crates.io |
| `four-cc` | 0.4.0 | crates.io |
| `fs-err` | 3.3.3 | crates.io |
| `fugit` | 0.3.9 | crates.io |
| `futures-channel` | 0.3.34 | crates.io |
| `futures-concurrency` | 7.7.1 | crates.io |
| `futures-core` | 0.3.34 | crates.io |
| `futures-io` | 0.3.34 | crates.io |
| `futures-macro` | 0.3.34 | crates.io |
| `futures-sink` | 0.3.34 | crates.io |
| `futures-task` | 0.3.34 | crates.io |
| `futures-util` | 0.3.34 | crates.io |
| `g2gen` | 1.2.2 | crates.io |
| `g2p` | 1.2.2 | crates.io |
| `g2poly` | 1.2.2 | crates.io |
| `gcd` | 2.3.0 | crates.io |
| `getrandom` | 0.2.17 | crates.io |
| `getrandom` | 0.3.4 | crates.io |
| `getrandom` | 0.4.4 | crates.io |
| `gpu-allocator` | 0.28.0 | crates.io |
| `guillotiere` | 0.7.0 | crates.io |
| `h264-reader` | 0.8.0 | crates.io |
| `half` | 2.7.1 | crates.io |
| `hash32` | 0.3.1 | crates.io |
| `hashbrown` | 0.14.5 | crates.io |
| `hashbrown` | 0.15.5 | crates.io |
| `hashbrown` | 0.16.1 | crates.io |
| `hashbrown` | 0.17.2 | crates.io |
| `hashlink` | 0.12.3 | crates.io |
| `heapless` | 0.9.4 | crates.io |
| `heck` | 0.5.0 | crates.io |
| `hermit-abi` | 0.5.3 | crates.io |
| `hex` | 0.4.3 | crates.io |
| `hmac` | 0.13.0 | crates.io |
| `http` | 1.6.0 | crates.io |
| `httparse` | 1.10.1 | crates.io |
| `httpdate` | 1.0.4 | crates.io |
| `hybrid-array` | 0.4.16 | crates.io |
| `idna` | 1.1.0 | crates.io |
| `image` | 0.25.10 | crates.io |
| `inout` | 0.1.4 | crates.io |
| `inout` | 0.2.6 | crates.io |
| `intrusive-collections` | 0.10.3 | crates.io |
| `ipnet` | 2.12.3 | crates.io |
| `is_terminal_polyfill` | 1.70.2 | crates.io |
| `itertools` | 0.10.5 | crates.io |
| `itertools` | 0.13.0 | crates.io |
| `itertools` | 0.14.0 | crates.io |
| `itertools` | 0.15.0 | crates.io |
| `itoa` | 1.0.19 | crates.io |
| `jni` | 0.21.1 | crates.io |
| `jni` | 0.22.5 | crates.io |
| `jni-macros` | 0.22.5 | crates.io |
| `jni-sys` | 0.3.1 | crates.io |
| `jni-sys` | 0.4.1 | crates.io |
| `jni-sys-macros` | 0.4.1 | crates.io |
| `jobserver` | 0.1.36 | crates.io |
| `js-sys` | 0.3.107 | crates.io |
| `khronos-egl` | 6.0.0 | crates.io |
| `lazy_static` | 1.5.1 | crates.io |
| `libc` | 0.2.192 | crates.io |
| `litrs` | 1.1.0 | crates.io |
| `lock_api` | 0.4.14 | crates.io |
| `log` | 0.4.35 | crates.io |
| `md-5` | 0.11.0 | crates.io |
| `memmap2` | 0.9.12 | crates.io |
| `mime` | 0.3.18 | crates.io |
| `minimal-lexical` | 0.2.1 | crates.io |
| `mp4ra-rust` | 0.3.0 | crates.io |
| `mpeg4-audio-const` | 0.2.0 | crates.io |
| `naga` | 30.0.2 | crates.io |
| `naga-types` | 30.0.2 | crates.io |
| `nasm-rs` | 0.3.2 | crates.io |
| `nb` | 0.1.3 | crates.io |
| `nb` | 1.1.0 | crates.io |
| `ndk` | 0.9.0 | crates.io |
| `ndk-context` | 0.1.1 | crates.io |
| `ndk-sys` | 0.6.0+11769913 | crates.io |
| `num-bigint` | 0.4.8 | crates.io |
| `num-bigint` | 0.5.1 | crates.io |
| `num-conv` | 0.2.2 | crates.io |
| `num-derive` | 0.4.2 | crates.io |
| `num-integer` | 0.1.47 | crates.io |
| `num-traits` | 0.2.19 | crates.io |
| `num_threads` | 0.1.8 | crates.io |
| `oid-registry` | 0.8.1 | crates.io |
| `once_cell` | 1.21.4 | crates.io |
| `once_cell_polyfill` | 1.70.2 | crates.io |
| `oneshot` | 0.2.1 | crates.io |
| `opaque-debug` | 0.3.1 | crates.io |
| `openssl-probe` | 0.2.2 | crates.io |
| `opus-decoder` | 0.1.1 | crates.io |
| `ordered-stream` | 0.2.1 | crates.io |
| `panic-halt` | 1.0.0 | crates.io |
| `parking_lot` | 0.12.5 | crates.io |
| `parking_lot_core` | 0.9.12 | crates.io |
| `password-hash` | 0.6.1 | crates.io |
| `paste` | 1.0.15 | crates.io |
| `pastey` | 0.2.3 | crates.io |
| `pbkdf2` | 0.13.0 | crates.io |
| `percent-encoding` | 2.3.2 | crates.io |
| `petgraph` | 0.7.1 | crates.io |
| `petgraph` | 0.8.3 | crates.io |
| `piper` | 0.2.5 | crates.io |
| `pkg-config` | 0.3.34 | crates.io |
| `plain` | 0.2.3 | crates.io |
| `png` | 0.18.1 | crates.io |
| `poll-promise` | 0.3.0 | crates.io |
| `pollster` | 1.0.3 | crates.io |
| `polycool` | 0.4.0 | crates.io |
| `powerfmt` | 0.2.1 | crates.io |
| `ppv-lite86` | 0.2.21 | crates.io |
| `presser` | 0.3.1 | crates.io |
| `proc-macro-crate` | 3.5.0 | crates.io |
| `proc-macro-error-attr2` | 2.0.0 | crates.io |
| `proc-macro-error2` | 2.0.1 | crates.io |
| `proc-macro2` | 1.0.107 | crates.io |
| `proc-macro2` | 1.0.113 | crates.io |
| `profiling` | 1.0.18 | crates.io |
| `qrcode` | 0.15.0 | crates.io |
| `quick-error` | 2.0.1 | crates.io |
| `quote` | 1.0.47 | crates.io |
| `rand` | 0.10.5 | crates.io |
| `rand` | 0.9.5 | crates.io |
| `rand_chacha` | 0.9.0 | crates.io |
| `rand_core` | 0.10.1 | crates.io |
| `rand_core` | 0.6.4 | crates.io |
| `rand_core` | 0.9.5 | crates.io |
| `range-alloc` | 0.1.5 | crates.io |
| `raw-window-metal` | 1.1.0 | crates.io |
| `rcgen` | 0.14.12 | crates.io |
| `read-fonts` | 0.46.0 | crates.io |
| `regex` | 1.13.2 | crates.io |
| `regex-automata` | 0.4.19 | crates.io |
| `regex-syntax` | 0.8.12 | crates.io |
| `regress` | 0.12.0 | crates.io |
| `renderdoc-sys` | 1.1.0 | crates.io |
| `reqwest` | 0.13.5 | crates.io |
| `rfc6381-codec` | 0.2.0 | crates.io |
| `riscv-rt-macros` | 0.2.2 | crates.io |
| `roxmltree` | 0.21.3 | crates.io |
| `rp-binary-info` | 0.1.2 | crates.io |
| `rp-hal-common` | 0.1.0 | crates.io |
| `rp2040-hal` | 0.12.0 | crates.io |
| `rp2040-hal-macros` | 0.1.0 | crates.io |
| `rp235x-hal` | 0.4.0 | crates.io |
| `rp235x-hal-macros` | 0.1.0 | crates.io |
| `rustc_version` | 0.2.3 | crates.io |
| `rustc_version` | 0.4.1 | crates.io |
| `rusticata-macros` | 4.1.0 | crates.io |
| `rustls-pki-types` | 1.16.0 | crates.io |
| `rustls-platform-verifier` | 0.7.1 | crates.io |
| `rustls-platform-verifier-android` | 0.2.0 | crates.io |
| `rustversion` | 1.0.23 | crates.io |
| `scoped-tls` | 1.0.1 | crates.io |
| `scopeguard` | 1.2.0 | crates.io |
| `security-framework` | 3.7.0 | crates.io |
| `security-framework-sys` | 2.17.0 | crates.io |
| `semver` | 0.9.0 | crates.io |
| `semver` | 1.0.28 | crates.io |
| `semver-parser` | 0.7.0 | crates.io |
| `send_wrapper` | 0.6.0 | crates.io |
| `serde` | 1.0.230 | crates.io |
| `serde_core` | 1.0.230 | crates.io |
| `serde_derive` | 1.0.230 | crates.io |
| `serde_json` | 1.0.157 | crates.io |
| `serde_path_to_error` | 0.1.20 | crates.io |
| `serde_repr` | 0.1.21 | crates.io |
| `serde_spanned` | 1.1.3 | crates.io |
| `serde_urlencoded` | 0.7.1 | crates.io |
| `sha1` | 0.10.7 | crates.io |
| `sha1` | 0.11.0 | crates.io |
| `sha2` | 0.11.3 | crates.io |
| `sha2-const-stable` | 0.1.0 | crates.io |
| `sha3` | 0.10.9 | crates.io |
| `shake` | 0.1.0 | crates.io |
| `shellexpand` | 3.1.2 | crates.io |
| `shlex` | 2.0.1 | crates.io |
| `signal-hook-registry` | 1.4.9 | crates.io |
| `simdutf8` | 0.1.5 | crates.io |
| `siphasher` | 1.0.5 | crates.io |
| `skrifa` | 0.49.0 | crates.io |
| `smallvec` | 1.16.7 | crates.io |
| `smol_str` | 0.2.2 | crates.io |
| `socket2` | 0.6.7 | crates.io |
| `sponge-cursor` | 0.1.0 | crates.io |
| `stable_deref_trait` | 1.2.1 | crates.io |
| `static_assertions` | 1.1.0 | crates.io |
| `string_cache` | 0.8.9 | crates.io |
| `syn` | 1.0.109 | crates.io |
| `syn` | 2.0.119 | crates.io |
| `syn` | 3.0.10 | crates.io |
| `syn` | 3.0.12 | crates.io |
| `sys-locale` | 0.3.2 | crates.io |
| `tempfile` | 3.27.0 | crates.io |
| `term` | 1.2.1 | crates.io |
| `thin-vec` | 0.2.21 | crates.io |
| `thiserror` | 1.0.69 | crates.io |
| `thiserror` | 2.0.21 | crates.io |
| `thiserror-impl` | 1.0.69 | crates.io |
| `thiserror-impl` | 2.0.21 | crates.io |
| `thread_local` | 1.1.10 | crates.io |
| `time` | 0.3.55 | crates.io |
| `time-core` | 0.1.9 | crates.io |
| `time-macros` | 0.2.32 | crates.io |
| `tokio-rustls` | 0.26.6 | crates.io |
| `toml` | 1.2.3+spec-1.1.0 | crates.io |
| `toml_datetime` | 1.1.3+spec-1.1.0 | crates.io |
| `toml_edit` | 0.25.22+spec-1.1.0 | crates.io |
| `toml_parser` | 1.1.7+spec-1.1.0 | crates.io |
| `toml_writer` | 1.2.0+spec-1.1.0 | crates.io |
| `ttf-parser` | 0.25.1 | crates.io |
| `tungstenite` | 0.29.0 | crates.io |
| `tungstenite` | 0.30.0 | crates.io |
| `type-map` | 0.5.1 | crates.io |
| `typenum` | 1.20.1 | crates.io |
| `unicase` | 2.10.0 | crates.io |
| `unicode-script` | 0.5.9 | crates.io |
| `unicode-segmentation` | 1.14.0 | crates.io |
| `unicode-width` | 0.1.14 | crates.io |
| `unicode-width` | 0.2.3 | crates.io |
| `unicode-xid` | 0.2.6 | crates.io |
| `universal-hash` | 0.5.1 | crates.io |
| `universal-hash` | 0.6.1 | crates.io |
| `url` | 2.5.9 | crates.io |
| `usbd-hid` | 0.10.2 | crates.io |
| `usbd-hid-descriptors` | 0.10.2 | crates.io |
| `usbd-hid-macros` | 0.10.2 | crates.io |
| `vcell` | 0.1.3 | crates.io |
| `vcpkg` | 0.2.15 | crates.io |
| `version_check` | 0.9.5 | crates.io |
| `vk-mem` | 0.4.0 | crates.io |
| `volatile-register` | 0.2.2 | crates.io |
| `wasm-bindgen` | 0.2.130 | crates.io |
| `wasm-bindgen-futures` | 0.4.80 | crates.io |
| `wasm-bindgen-macro` | 0.2.130 | crates.io |
| `wasm-bindgen-macro-support` | 0.2.130 | crates.io |
| `wasm-bindgen-shared` | 0.2.130 | crates.io |
| `web-sys` | 0.3.107 | crates.io |
| `web-time` | 1.1.0 | crates.io |
| `webbrowser` | 1.2.8 | crates.io |
| `weezl` | 0.1.12 | crates.io |
| `wgpu` | 30.0.2 | crates.io |
| `wgpu-core` | 30.0.2 | crates.io |
| `wgpu-core-deps-apple` | 30.0.2 | crates.io |
| `wgpu-core-deps-emscripten` | 30.0.2 | crates.io |
| `wgpu-core-deps-wasm` | 30.0.2 | crates.io |
| `wgpu-core-deps-windows-linux-android` | 30.0.2 | crates.io |
| `wgpu-hal` | 30.0.2 | crates.io |
| `wgpu-naga-bridge` | 30.0.2 | crates.io |
| `wgpu-types` | 30.0.2 | crates.io |
| `windows` | 0.62.2 | crates.io |
| `windows-collections` | 0.3.2 | crates.io |
| `windows-core` | 0.62.2 | crates.io |
| `windows-future` | 0.3.2 | crates.io |
| `windows-implement` | 0.60.2 | crates.io |
| `windows-interface` | 0.59.3 | crates.io |
| `windows-link` | 0.100.0 | crates.io |
| `windows-link` | 0.101.0 | crates.io |
| `windows-link` | 0.2.1 | crates.io |
| `windows-numerics` | 0.3.1 | crates.io |
| `windows-result` | 0.4.1 | crates.io |
| `windows-strings` | 0.5.1 | crates.io |
| `windows-sys` | 0.101.0 | crates.io |
| `windows-sys` | 0.45.0 | crates.io |
| `windows-sys` | 0.52.0 | crates.io |
| `windows-sys` | 0.59.0 | crates.io |
| `windows-sys` | 0.61.2 | crates.io |
| `windows-targets` | 0.42.2 | crates.io |
| `windows-targets` | 0.52.6 | crates.io |
| `windows-threading` | 0.2.1 | crates.io |
| `windows_aarch64_gnullvm` | 0.42.2 | crates.io |
| `windows_aarch64_gnullvm` | 0.52.6 | crates.io |
| `windows_aarch64_msvc` | 0.42.2 | crates.io |
| `windows_aarch64_msvc` | 0.52.6 | crates.io |
| `windows_i686_gnu` | 0.42.2 | crates.io |
| `windows_i686_gnu` | 0.52.6 | crates.io |
| `windows_i686_gnullvm` | 0.52.6 | crates.io |
| `windows_i686_msvc` | 0.42.2 | crates.io |
| `windows_i686_msvc` | 0.52.6 | crates.io |
| `windows_x86_64_gnu` | 0.42.2 | crates.io |
| `windows_x86_64_gnu` | 0.52.6 | crates.io |
| `windows_x86_64_gnullvm` | 0.42.2 | crates.io |
| `windows_x86_64_gnullvm` | 0.52.6 | crates.io |
| `windows_x86_64_msvc` | 0.42.2 | crates.io |
| `windows_x86_64_msvc` | 0.52.6 | crates.io |
| `wl-clipboard-rs` | 0.9.5 | crates.io |
| `x11rb` | 0.13.2 | crates.io |
| `x11rb-protocol` | 0.13.2 | crates.io |
| `x509-parser` | 0.18.1 | crates.io |
| `yasna` | 0.6.0 | crates.io |

### MIT OR Apache-2.0 OR BSD-1-Clause (1)

| Crate | Version | From |
|---|---|---|
| `fiat-crypto` | 0.3.0 | crates.io |

### MIT OR Apache-2.0 OR LGPL-2.1-or-later (2)

| Crate | Version | From |
|---|---|---|
| `r-efi` | 5.3.0 | crates.io |
| `r-efi` | 7.2.0 | crates.io |

### MIT OR Apache-2.0 OR Zlib (6)

| Crate | Version | From |
|---|---|---|
| `cursor-icon` | 1.2.0 | crates.io |
| `glow` | 0.17.0 | crates.io |
| `raw-window-handle` | 0.6.2 | crates.io |
| `xkeysym` | 0.2.1 | crates.io |
| `zune-core` | 0.5.5 | crates.io |
| `zune-jpeg` | 0.5.17 | crates.io |

### MIT OR BSD-3-Clause (1)

| Crate | Version | From |
|---|---|---|
| `if-addrs` | 0.15.0 | crates.io |

### MIT OR Zlib OR Apache-2.0 (2)

| Crate | Version | From |
|---|---|---|
| `miniz_oxide` | 0.8.9 | crates.io |
| `miniz_oxide` | 0.9.1 | crates.io |

### MPL-2.0 (1)

| Crate | Version | From |
|---|---|---|
| `option-ext` | 0.2.0 | crates.io |

### Unicode-3.0 (18)

| Crate | Version | From |
|---|---|---|
| `icu_collections` | 2.3.0 | crates.io |
| `icu_locale_core` | 2.4.0 | crates.io |
| `icu_normalizer` | 2.3.0 | crates.io |
| `icu_normalizer_data` | 2.3.0 | crates.io |
| `icu_properties` | 2.3.0 | crates.io |
| `icu_properties_data` | 2.3.0 | crates.io |
| `icu_provider` | 2.4.0 | crates.io |
| `litemap` | 0.8.3 | crates.io |
| `potential_utf` | 0.1.6 | crates.io |
| `tinystr` | 0.8.5 | crates.io |
| `writeable` | 0.6.4 | crates.io |
| `yoke` | 0.8.4 | crates.io |
| `yoke-derive` | 0.8.4 | crates.io |
| `zerofrom` | 0.1.8 | crates.io |
| `zerofrom-derive` | 0.1.8 | crates.io |
| `zerotrie` | 0.2.5 | crates.io |
| `zerovec` | 0.11.9 | crates.io |
| `zerovec-derive` | 0.11.7 | crates.io |

### Unlicense OR MIT (18)

| Crate | Version | From |
|---|---|---|
| `aho-corasick` | 1.1.5 | crates.io |
| `boa_ast` | 0.22.0 | crates.io |
| `boa_engine` | 0.22.0 | crates.io |
| `boa_gc` | 0.22.0 | crates.io |
| `boa_interner` | 0.22.0 | crates.io |
| `boa_macros` | 0.22.0 | crates.io |
| `boa_parser` | 0.22.0 | crates.io |
| `boa_string` | 0.22.0 | crates.io |
| `byteorder` | 1.5.1 | crates.io |
| `byteorder-lite` | 0.1.0 | crates.io |
| `globset` | 0.4.22 | crates.io |
| `memchr` | 2.8.4 | crates.io |
| `same-file` | 1.0.6 | crates.io |
| `small_btree` | 0.1.0 | crates.io |
| `tag_ptr` | 0.1.0 | crates.io |
| `termcolor` | 1.4.1 | crates.io |
| `walkdir` | 2.5.1 | crates.io |
| `winapi-util` | 0.1.11 | crates.io |

### Zlib (4)

| Crate | Version | From |
|---|---|---|
| `foldhash` | 0.1.5 | crates.io |
| `foldhash` | 0.2.0 | crates.io |
| `slotmap` | 1.1.1 | crates.io |
| `zlib-rs` | 0.6.10 | crates.io |

### Zlib OR Apache-2.0 OR MIT (19)

| Crate | Version | From |
|---|---|---|
| `bytemuck` | 1.25.2 | crates.io |
| `bytemuck_derive` | 1.12.1 | crates.io |
| `dispatch2` | 0.3.1 | crates.io |
| `objc2-app-kit` | 0.3.2 | crates.io |
| `objc2-audio-toolbox` | 0.3.2 | crates.io |
| `objc2-avf-audio` | 0.3.2 | crates.io |
| `objc2-core-audio` | 0.3.2 | crates.io |
| `objc2-core-audio-types` | 0.3.2 | crates.io |
| `objc2-core-foundation` | 0.3.2 | crates.io |
| `objc2-core-graphics` | 0.3.2 | crates.io |
| `objc2-core-media` | 0.3.2 | crates.io |
| `objc2-core-text` | 0.3.2 | crates.io |
| `objc2-core-video` | 0.3.2 | crates.io |
| `objc2-io-surface` | 0.3.2 | crates.io |
| `objc2-metal` | 0.3.2 | crates.io |
| `objc2-quartz-core` | 0.3.2 | crates.io |
| `objc2-ui-kit` | 0.3.2 | crates.io |
| `objc2-video-toolbox` | 0.3.2 | crates.io |
| `wide` | 1.8.0 | crates.io |
