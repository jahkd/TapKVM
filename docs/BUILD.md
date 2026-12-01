# Building TapKVM

Long-term buildability is a design goal (DECISIONS.md D35):
- pinned toolchain;
- committed `Cargo.lock`;
- optional fully vendored sources;
- a pinned build image;
- no Node/npm.

## Toolchain: project-local Rust (the "venv" way)

```bash
source scripts/rust-env.sh          # first time: installs rustup + Rust 1.100.1 into .rust/
cargo build --workspace             # uses the pinned toolchain (rust-toolchain.toml)
tapkvm_deactivate                      # leave the environment
```
- Everything lives in `.rust/` (git-ignored, about 1.5 GB with caches).
- Nothing goes into `~/.cargo`, `~/.rustup` or system paths; your distro Rust is untouched.
- Delete `.rust/` to remove it.

**Alternatives:**
- **Global rustup:** `rustup` honours `rust-toolchain.toml` automatically.
- **Docker dev image:** `scripts/dev.sh cargo test --workspace` (image `tapkvm-dev:1.100.1`, docker/dev.Dockerfile).

## Building

```bash
cargo build --release -p tapkvm-server                       # server + netd + admin CLI (one binary)
cargo build --release -p tapkvm-client                       # desktop GUI client
cargo build --release -p tapkvm-client --no-default-features # headless client (CLI + GStreamer playback)
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

**System packages for the GUI client on Linux** (headers):
```bash
sudo apt install pkg-config libasound2-dev libx11-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev
```
- The server needs no system libraries at build time: SQLite is bundled and TLS is pure Rust (rustls + ring).
- **At run time** the server needs `gst-launch-1.0` (+ plugins) and `v4l2-ctl`; `setup-pi.sh` installs them.

## Cross-compiling for the Pis (and Linux/Windows servers)

```bash
scripts/build-all.sh                                   # all targets → dist/<target>/ (+ SHA256SUMS)
scripts/build-all.sh arm-unknown-linux-musleabihf      # one target
```
- This runs in `docker/cross.Dockerfile`: Rust 1.100.1, plus **zig 0.17.1** (checksum-pinned) as the C cross-compiler/linker, plus `cargo-zigbuild 0.24.1`.
- The output is **static musl binaries**: copy them and run, with no shared-library mismatches.

| Target | Devices |
|---|---|
| `arm-unknown-linux-musleabihf` | Pi Zero W / Pi 1 (ARMv6) |
| `armv7-unknown-linux-musleabihf` | Zero 2 W / Pi 2 / 3 / 4 on 32-bit OS |
| `aarch64-unknown-linux-musl` | Pi 3 / 4 / 5 on 64-bit OS, ARM Linux PCs |
| `x86_64-unknown-linux-musl` | Linux PCs |
| `x86_64-pc-windows-gnu` | Windows server (`tapkvm-server.exe`) |

**The desktop GUI client** links each OS's native libraries, so it is built **natively** on each platform. `.github/workflows/ci.yml` does that for:
- Linux x64 and arm64;
- macOS Apple Silicon and Intel, combined into a universal binary with `lipo`;
- Windows x64 and arm64.

Locally, on each OS, run `cargo build --release -p tapkvm-client`.

## Web GUI stylesheet (Tailwind CSS 4, no Node)

- The GUI's CSS is compiled from `crates/tapkvm-server/web/src/app.css` into `crates/tapkvm-server/web/app.css`. That output is **committed and embedded into the binary**, so normal builds never need this step.
- After changing classes in `index.html`, `setup.html` or `*.js`, run:
```bash
scripts/build-css.sh            # or --watch while editing
```
- Only the files listed with `@source` in `web/src/app.css` are scanned (`source(none)`). Add new GUI files there.
- It downloads the official **standalone** Tailwind CLI (v4.3.5) once into `tools/`.
  - The binary's SHA-256 is recorded in `tools/tailwind.sha256` on first use, and later runs refuse a changed binary.
  - Commit `tools/tailwind.sha256` (but not the binary).

## Updating dependencies

```bash
source scripts/rust-env.sh
python3 scripts/upgrade-deps.py       # bump every crate to its newest *stable* release
cargo update                          # refresh Cargo.lock
cargo build --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
docker compose -f docker/compose.test.yml up --build --abort-on-container-exit --exit-code-from tester
```
- Pre-releases are never chosen.
- To move to a newer Rust: edit `rust-toolchain.toml`, the `rust:` tags in `docker/*.Dockerfile`, and `rust-version` in `Cargo.toml`, then run the same checks.

## Building in 20 years (offline, reproducible)

```bash
scripts/vendor.sh --archive          # vendor/ + .cargo/config.toml + tapkvm-src-vendored-<ver>.tar.gz
docker save tapkvm-dev:1.100.1 | gzip > tapkvm-dev-1.100.1.tar.gz
```
Keep both archives with each release. To build later with no internet:
```bash
docker load < tapkvm-dev-1.100.1.tar.gz
tar xzf tapkvm-src-vendored-<ver>.tar.gz && cd tapkvm
scripts/dev.sh cargo build --release --offline -p tapkvm-server
```
- `.cargo/config.toml` (created by `vendor.sh`, git-ignored) points Cargo at `vendor/`.
- Delete it to go back to crates.io.
