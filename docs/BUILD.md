# Build TapKVM

It must be possible to build TapKVM for a long time. This is a design goal (DECISIONS.md D35):
- pinned toolchain
- committed `Cargo.lock`
- optional fully vendored sources
- a pinned build image
- no Node.js or npm for the server. Only a change of the admin page needs them ("Admin page").

## Which command builds what

| Part | Build it on | Command | Output |
|---|---|---|---|
| Server, for all boards and PCs | Linux with Docker | `scripts/build-all.sh`, then `scripts/package.sh all` | `dist/prod/bin/linux-*`, `dist/prod/packages/` |
| Client for Linux | Linux with Docker | the same two commands | the same folders |
| Client for Windows | Linux with Docker, or Windows | `scripts/build-all.sh`. The setup program: `packaging\windows\setup.ps1` on Windows | `dist/prod/bin/windows-*` |
| Client for macOS | a Mac with Apple Silicon | `scripts/build-macos.sh --check`, then `scripts/build-macos.sh` | `dist/prod/bin/macos-apple-silicon/` |
| Android app | Linux or a Mac | `scripts/build-android.sh --setup` one time, then `scripts/build-all.sh android` | `dist/prod/bin/android/` |
| iPhone and iPad app | a Mac with Apple Silicon and Xcode | `scripts/build-ios.sh --check`, then `scripts/build-ios.sh` ([IOS.md](IOS.md)) | `~/.cache/tapkvm/ios-build/` |
| Firmware for the Pico and Pico 2 | Linux | `scripts/build-firmware.sh` | `dist/prod/firmware/` |
| Admin page | Linux or a Mac with Node.js | `scripts/build-portal.sh` | `crates/tapkvm-server/web/`, a part of the server |

GitHub builds all of these for a release (`.github/workflows/ci.yml`). The sections below have the details of each part.

## Production and development builds (D104)

```bash
scripts/build-all.sh                    # production, every target -> dist/prod/bin/<platform>/
scripts/build-all.sh --variant dev      # development (test switches, D142) -> dist/dev/bin/<platform>/
scripts/package.sh all                  # production .deb/.rpm -> dist/prod/packages/
scripts/package.sh all --variant dev    # tapkvm-server-dev packages -> dist/dev/packages/
```

### The dist/ folder (D142)

```text
dist/
  prod/                      production builds
    bin/<platform>/          tapkvm-server and, where one is built, tapkvm-client
                             and tapkvm-client-compat (or tapkvm-client.exe on
                             Windows, tapkvm-android.apk); SHA256SUMS, VARIANT
    packages/                .deb and .rpm of this version only
    firmware/                the bridge firmware: one .uf2 for each board (D202)
    PLATFORMS.md             which folder is for which device
    sbom.cdx.json            what every binary is made of
  dev/                       the same for development builds
  release/<part>-<version>/  signed, publishable releases: only the files in their SHA256SUMS
```

`<platform>` is the name that the release uses for it: `linux-armv7`, `linux-aarch64`, `linux-riscv64`, `linux-x86_64`, `windows-x64`, `windows-arm64`, `android`, and on a Mac `macos-apple-silicon` (Apple Silicon only, D147). `scripts/lib/dist.sh` is the one place that knows the layout.

A build first clears its own output (all of `dist/<variant>/bin/`, or the folders of the named targets). It fails if a target does not make all of its binaries, and it checks the layout at the end. `scripts/package.sh all` starts from an empty packages folder. `scripts/check.sh` fails on all files in `dist/` outside this layout. This includes a build folder from before 1.0.14: delete it, and the build makes it again in its new place.

A production build refuses development-only features. Development packages are named `tapkvm-server-dev` and conflict with `tapkvm-server`. Never put a development build on a production device.

## Toolchain: project-local Rust (the "venv" way)

```bash
source scripts/rust-env.sh          # first time: installs rustup + Rust 1.100.1 into ~/.cache/tapkvm/rust
cargo build --workspace             # uses the pinned toolchain (rust-toolchain.toml)
tapkvm_deactivate                      # leave the environment
```
- Everything lives in `~/.cache/tapkvm/` (`scripts/paths.sh`, D105): the toolchain in `rust/` (about 3 GB with the crate cache), builds in `target/` and `target-cross/`. The project folder holds only the project and the packages in `dist/`.
- Nothing goes into `~/.cargo`, `~/.rustup` or system paths. The Rust of your distribution does not change.
- To remove it all, delete `~/.cache/tapkvm/`. `scripts/bootstrap.sh` sets it up again. To put it in a different place, set `TAPKVM_CACHE`.

**Alternatives:**
- **Global rustup:** `rustup` honours `rust-toolchain.toml` automatically.
- **Docker dev image:** `scripts/dev.sh cargo test --workspace` (image `tapkvm-dev:1.100.1`, docker/dev.Dockerfile).

## Build commands

```bash
cargo build --release -p tapkvm-server                       # server + netd + admin CLI (one binary)
cargo build --release -p tapkvm-client                       # the client (a window program)
cargo build -p tapkvm-client --features test-tools --bin tapkvm-test-client  # test-only stream client (never released)
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

**System packages for the client on Linux** (headers):
```bash
sudo apt install pkg-config libasound2-dev libx11-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev
```
- The server needs no system libraries at build time: SQLite is bundled and TLS is pure Rust (rustls + ring).
- **At run time** the server needs `gst-launch-1.0` (+ plugins) and `v4l2-ctl`. `setup-pi.sh` installs them.

**The Android app** (D157, D166, docs/ANDROID.md) is built only for Android, with its own script. Cargo builds the Rust engine, then Gradle builds the Kotlin app around it. It needs a JDK 17 or newer (Android Studio's JDK is found by itself).
```bash
scripts/build-android.sh --setup     # once: Rust targets, cargo-ndk, Android SDK parts, NDK and Gradle's files (you accept Google's licences)
scripts/build-all.sh android         # -> dist/prod/bin/android/tapkvm-android.apk
scripts/build-android.sh --ui-tests  # the screen tests, on a running emulator or phone
```

**The iPhone and iPad app** (D231, [IOS.md](IOS.md)) uses the same engine. It builds only on a Mac with Xcode.
```bash
scripts/build-ios.sh --test          # the tests, on one iPhone and one iPad in the simulator
scripts/build-ios.sh                 # the app for devices. DEVELOPMENT_TEAM=<team ID> signs it
```

## Cross-compiling for the Pis, Linux and Windows

```bash
scripts/build-all.sh                                   # all targets except Android and iOS → dist/prod/bin/<platform>/ (+ SHA256SUMS)
scripts/build-all.sh armv7-unknown-linux-musleabihf    # one target
scripts/build-all.sh --jobs 2                          # at most two builds at once (default: automatic)
```
- `scripts/build-all.sh --help` lists the options: `--variant prod|dev`, `--no-gui`, `--image-only`, `--jobs N` and `--max-load F` (how much of the machine the builds can use, `scripts/lib/load.sh`, default about 90% of the threads).
- This runs in `docker/cross.Dockerfile`: Rust 1.100.1, plus **zig 0.17.1** (checksum-pinned) as the C cross-compiler/linker, plus `cargo-zigbuild 0.24.1`, plus `nasm` for the x64 assembly of OpenH264. Without `nasm`, OpenH264 builds with no assembly and is slower. Thus the script stops if an x64 client has none (`openh264_asm_check` in `scripts/lib/dist.sh`).
- The output is **static musl binaries**: copy them and run, with no shared-library mismatches.

| Target | Devices |
|---|---|
| `armv7-unknown-linux-musleabihf` | Zero 2 W / Pi 2 / 3 / 4 on 32-bit OS |
| `aarch64-unknown-linux-musl` | Zero 2 W / Pi 3 / 4 / 5 on 64-bit OS, Rockchip (Radxa, Orange Pi), ARM Linux PCs |
| `riscv64gc-unknown-linux-musl` | RISC-V boards (VisionFive 2, Milk-V, …) |
| `x86_64-unknown-linux-musl` | Linux PCs |
| `x86_64-pc-windows-gnu` | Windows x64: the client (`tapkvm-client.exe`). The server is released for Linux only (D143) |
| `aarch64-pc-windows-gnullvm` | Windows on ARM (Snapdragon PCs): the client (D126) |
| `x86_64-unknown-linux-gnu` (client, as `tapkvm-client` in `linux-x86_64/`) | The Linux client for PCs, cross-built in the container against glibc 2.36 like the ARM ones (D131): Debian 12, Ubuntu 22.04 and newer. Beside it `tapkvm-client-compat`, the same client linked for glibc 2.17 for older systems (D153: Rocky Linux 8, Ubuntu 18.04 and newer) |
| `aarch64-unknown-linux-gnu` (client, in `linux-aarch64/`) | The Linux client for 64-bit ARM (Raspberry Pi 3 to 5 with a desktop, ARM laptops), cross-built. It needs glibc 2.35 or newer (Debian 12, Raspberry Pi OS bookworm, Ubuntu 22.04) and the sound library of the system (D126). `tapkvm-client-compat` beside it is linked for glibc 2.17 (D153: Debian 10, Raspberry Pi OS buster and newer) |
| `armv7-unknown-linux-gnueabihf` (client, in `linux-armv7/`) | The same for 32-bit ARM (Raspberry Pi 2 to 4 on a 32-bit OS) |

| Program | Linux x64 | Linux ARM64 | Linux ARMv7 | Linux RISC-V | Windows x64 | Windows ARM | macOS (Apple Silicon) |
|---|---|---|---|---|---|---|---|
| Server | yes | yes | yes | yes | not released ¹ | not released ¹ | not released ¹ |
| Client (window) | yes | yes | yes | no ² | yes | yes | on a Mac |

¹ D143: the server is released for Linux only. Capture, the USB keyboard/mouse, the installer and updates are Linux-only. Its code still compiles for macOS (`scripts/lib/check-macos.sh`), but no check compiles it for Windows. For tests, `scripts/build-macos.sh --with-server` builds it on a Mac. ² D144: not built.

Nothing is built for ARMv6 (Raspberry Pi Zero W, Pi 1, D194).

**macOS** is built on a Mac with `scripts/build-macos.sh`. The client links the Apple frameworks, which come with the macOS SDK. Their licence permits their use only on Apple hardware.

The script makes one set in `dist/prod/bin/`: `macos-apple-silicon/` (compiled for M-series processors), with `TapKVM.app`, a `.dmg` and `tapkvm-client` (the program in the app, on its own). From 1.0.15 there is no Intel or universal set (D147: macOS itself stops support for Intel Macs). The script runs on an Apple Silicon Mac and stops on an Intel one. On a Mac, `scripts/build-all.sh` does the Linux and Windows builds in Docker and then runs it. First run on a Mac (Apple Silicon) for 1.0.15.

**The scripts on macOS:** `build-all.sh` and the deploy scripts use only what macOS has too (bash 3.2, BSD tools, perl, Docker Desktop). `check.sh` also needs bash 4.4 or newer. The `.deb` and `.rpm` steps of `package.sh`, and thus `release.sh build`, need the GNU versions of `install`, `du` and `sed`. `release.sh build client` also needs GNU `tar`. The scripts that run on the device are Linux-only by nature.

The static musl builds are the server only. The client is a window program. It needs the C library of the system and its graphics and sound libraries. Thus it is built against glibc (`tapkvm-client` next to the server in `linux-x86_64/`, `linux-aarch64/` and `linux-armv7/`) and for Windows (`tapkvm-client.exe`). `--no-gui` skips the clients.

**On other platforms**, the client links the native libraries of each OS, so it is built **natively** there. `.github/workflows/ci.yml` does that for the list below. It also runs `scripts/build-macos.sh` for the macOS set, and a `coverage` job (docs/TESTING.md).
- Linux x64 and arm64
- macOS Apple Silicon (`aarch64-apple-darwin`, no Intel build, D147)
- Windows x64 and arm64.

Locally on a Linux PC, `scripts/build-all.sh` makes all of them except macOS. On a Mac, use `scripts/build-macos.sh`.

## Bridge firmware (D202)

`scripts/build-firmware.sh` builds the keyboard and mouse bridge for the Raspberry Pi Pico and Pico 2 into `dist/prod/firmware/`. The firmware is not in the workspace and has its own `Cargo.lock`. `--check` tests it and keeps no file. Each file also has the starter program (`firmware/tapkvm-hid-starter`, D248), which runs only the signed firmware of `firmware/signed/`. See [firmware/README.md](../firmware/README.md).

## Releases (D90)

[RELEASING.md](RELEASING.md) has the commands for each kind of release. The server and the clients have separate releases (D190). `scripts/release.sh bump server|client X.Y.Z` makes the release commit of one part and its tag. GitHub builds the published release from the tag (D160). On the PC, `scripts/release.sh build server|client` makes the release folder `dist/release/<part>-<version>/`.

A server release holds signed update packages and the .deb and .rpm of the server. A client release holds the client for each platform. Both have notes, a manifest and signed checksums. Versioning rules, the signing key and the checks: [RELEASING.md](RELEASING.md).

If both parts have the same version, `scripts/release.sh joint X.Y.Z` also makes one release with the files of both. It builds nothing (D199).

## Packages (.deb, .rpm, macOS app, Windows zip)

`scripts/package.sh` turns the binaries from `scripts/build-all.sh` into installable packages in `dist/prod/packages/` (`dist/dev/packages/` with `--variant dev`, + `SHA256SUMS`). Templates and maintainer scripts live in `packaging/`. No third-party packaging tools: `dpkg-deb`, `rpmbuild`, `codesign`/`diskutil` (macOS only) and `cargo xtask zip` (reproducible zip, in Rust).

```bash
scripts/build-all.sh                         # dist/prod/bin/<platform>/ + dist/prod/sbom.cdx.json
scripts/package.sh all                       # = make package: .deb and .rpm for every built arch + the SBOM
scripts/package.sh deb amd64                 # one arch: amd64 | arm64 | armhf | riscv64
scripts/package.sh verify-deb amd64          # install → check → purge in a clean debian:stable-slim container
scripts/package.sh rpm amd64                 # .rpm (rpmbuild, or the docker/rpm.Dockerfile image)
scripts/package.sh verify-rpm amd64          # the same install test in a clean rockylinux:9 container
scripts/package.sh macos --binary dist/prod/bin/macos-apple-silicon/tapkvm-client   # TapKVM.app (+ .dmg on macOS)
scripts/package.sh windows --exe tapkvm-client.exe --arch x64 # portable zip
```

| Package | From | Contents |
|---|---|---|
| `tapkvm-server_<ver>_armhf.deb` | `armv7-unknown-linux-musleabihf` | Pi 2/3/4 and Zero 2 W on 32-bit OS. It refuses to install on ARMv6 (D194) |
| `tapkvm-server_<ver>_arm64.deb` | `aarch64-unknown-linux-musl` | Pi 3/4/5 on 64-bit OS |
| `tapkvm-server_<ver>_amd64.deb` | `x86_64-unknown-linux-musl` | Linux PCs |
| `tapkvm-server_<ver>_riscv64.deb` | `riscv64gc-unknown-linux-musl` | RISC-V boards (VisionFive 2, Milk-V, …) |
| `tapkvm-client_<ver>_<arch>.deb` | `linux-x86_64/`, `linux-aarch64/`, `linux-armv7/` `tapkvm-client` (glibc) | the client for amd64, arm64 and armhf (ARMv7 and up), none for riscv64 |
| `tapkvm-client-compat_<ver>_<arch>.deb` | the same folders, `tapkvm-client-compat` (glibc 2.17) | the same client for older systems (D153). It and `tapkvm-client` replace each other |

**`tapkvm-server` .deb:**
- `/usr/bin/tapkvm-server`, and the units `tapkvm-server.service` / `tapkvm-netd.service` in `/usr/lib/systemd/system/`. These are the `deploy/` units, with `ExecStart` changed from `/usr/local/bin` to `/usr/bin` at build time. `deploy/` does not change, because `setup-pi.sh` uses that layout.
- `/usr/share/tapkvm/`: the complete installer tree from `cargo xtask release-tree`. It has the scripts with every installer step and preflight check, and `deploy/` with the update keys. It also has the board and OS profiles and the docs, the same files as an update package. The wrapper **`/usr/share/tapkvm/setup-pi.sh`** runs the installer with `--binary /usr/bin/tapkvm-server`. Then it makes `/usr/local/bin/tapkvm-server` a symlink to the packaged binary.
- Depends: GStreamer tools + base/good plugins. Recommends: plugins-bad, v4l-utils, NetworkManager, avahi, … (the `setup-pi.sh` list). Static musl binary: no libc dependency.
- **The installation does not set up anything.** `postinst` only prints the next step (`sudo /usr/share/tapkvm/setup-pi.sh`). It creates no user, no config and enables nothing. Upgrades restart services that are running. Purge keeps `/etc/tapkvm` and `/var/lib/tapkvm` (database, audit chain).

**`tapkvm-client` .deb and .rpm** (D131, D144): `/usr/bin/tapkvm-client` (the client, `dist/<variant>/bin/linux-*/tapkvm-client`), the full-screen launcher `/usr/bin/tapkvm-client-kiosk`, the menu entry and icons, from `packaging/client/`. Links keep the names of 1.0.14 working: `/usr/bin/tapkvm-viewer` → `tapkvm-client` and `/usr/bin/tapkvm-viewer-kiosk` → `tapkvm-client-kiosk`.

The package replaces the `tapkvm-viewer` package of 1.0.14 (deb: Conflicts, Replaces, Provides, rpm: Obsoletes). It keeps the settings of the user, the trusted servers and the full screen at login. An upgrade from the headless `tapkvm-client` of 1.0.14 removes its TV box service (`tapkvm-client-tv`) and the `tapkvm-tv` account.

`Depends` names the C library version read from the program. The .deb refuses to install on ARMv6, and the installation starts nothing.

**Builds and checks:**
- `dpkg-deb --root-owner-group -Zxz` (xz so every Debian/Pi OS dpkg can read it). Without `dpkg-deb` on the host (or with `TAPKVM_DEB_DOCKER=1`) it runs in `debian:bookworm-slim`. The two ways give byte-identical packages.
- Reproducible: file times come from `SOURCE_DATE_EPOCH` (default: last commit time).
- `verify-deb` installs the server package with dependencies. It checks `--version`, `dpkg -s`, `systemd-analyze verify` of the units, and that no setup ran. Then it purges the package and checks that nothing stays (`packaging/deb/test-install.sh`). The client package has its own test (`packaging/deb/test-client.sh`). It checks the contents and the 1.0.14 links. If the C library of the test system is new enough, it also does an install, the checks of the full-screen launcher and a purge. The upgrade from 1.0.14 is tested by `packaging/test-client-upgrade.sh` (docs/TESTING.md). Foreign arches (`verify-deb armhf`) need qemu binfmt.

**macOS:** `TapKVM.app` (Info.plist with local-network/Bonjour usage strings for mDNS discovery, the binary in `Contents/MacOS`). On macOS the script also signs ad hoc (`codesign -s -`). The app is not notarized, so Gatekeeper asks one time. The script builds `TapKVM-<ver>.dmg` with `diskutil image create from` (compressed, UDZO, the volume named with `--volumeName`). The build Mac needs a macOS whose `diskutil image create from` accepts `--volumeName`. macOS 15 does not accept it, and `scripts/lib/macos-dmg.sh` tries it before the build (D152). On Linux, the script makes only the `.app` folder.

**Windows:** `tapkvm-client-<ver>-windows-<arch>.zip` is the portable client: `tapkvm-client.exe`, `tapkvm.ico`, `README.txt`, the licence, the third-party notices, the SBOM and `SHA256SUMS`. The apps update themselves from it. On Windows, `packaging\windows\setup.ps1 -Zip <zip> -Out <folder>` makes the setup program from it with Inno Setup 6 (`packaging/windows/tapkvm.iss`, D219), and `packaging\windows\test\test-setup.ps1` tests that. GitHub does both for a client release. The workflow *Windows setup* does it by hand.

**`.rpm`:** the same files as the `.deb` (one shared file tree in `package.sh`). `%post`/`%preun`/`%postun` do what the Debian maintainer scripts do. `rpmbuild` builds it from the prebuilt root (no stripping, no debug package). Without `rpmbuild` on the host, it runs in the `tapkvm-rpm:el9` image (Rocky Linux 9, `docker/rpm.Dockerfile`, built once). Arches for the server: x86_64, aarch64, armv7hl (the ARMv6 build), riscv64. Arches for the client: x86_64, aarch64, armv7hl.

CI (`.github/workflows/ci.yml`) builds all of these. On a tag, it attaches them to a draft release (D160, [RELEASING.md](RELEASING.md)).


**On a Mac:** `scripts/build-macos.sh --check` first (it builds nothing and says what is missing), then `scripts/build-macos.sh`.

**By device:** [PLATFORMS.md](PLATFORMS.md) tells which folder and file is for which device. `scripts/build-all.sh` copies it into `dist/prod/` (or `dist/dev/`). You can use a platform name in place of target names (D146):
- `scripts/build-all.sh pi-3` builds the server and the client for a Raspberry Pi 3B and up (64-bit and 32-bit).
- `linux-x86_64` (or `pc`) builds the server and the client for a Linux PC.

A target name builds that server only. `TAPKVM_BUILD_PLAN_ONLY=1` prints what a command would build and builds nothing.

## Supply chain: licenses, advisories, SBOM

**cargo-deny** checks the whole `Cargo.lock` against `deny.toml` for every platform we ship:
- **licenses:** allow-list of the permissive licenses that are in the tree (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0, MPL-2.0, the OFL/Ubuntu-font licences of the GUI fonts, …). A new license fails the check and is a policy decision.
- **advisories:** RustSec database (fetched online). Vulnerable or yanked crates fail. Unmaintained crates fail only for direct dependencies. An exception needs an advisory ID, a reason and a review date in `deny.toml`, never a general ignore.
- **bans:** `openssl`, `openssl-sys`, `native-tls` (D35). Duplicate versions are warnings (they come from the GUI stack).
- **sources:** crates.io only, no git dependencies.

```bash
scripts/bootstrap.sh --with-deny     # installs cargo-deny 0.22.3 into ~/.cache/tapkvm/rust/cargo/bin (once)
scripts/check.sh                     # runs `cargo deny check` when installed, else prints SKIP
scripts/check.sh --deny              # require it (fails if cargo-deny is missing)
scripts/check.sh --no-deny           # skip it (offline: advisories need the network)
make deny                            # full report incl. duplicate-version warnings
```

**SBOM:** `cargo xtask sbom` (`xtask/src/sbom.rs`) writes a **CycloneDX 1.5** JSON from `Cargo.lock` + `cargo metadata --locked`. It has every crate with name, version, purl `pkg:cargo/<name>@<version>`, the SHA-256 from `Cargo.lock` and its SPDX license expression. It also has the dependency graph. `scripts/build-all.sh` writes `dist/prod/sbom.cdx.json` (`dist/dev/` for a development build). The build copies it into the .debs (`/usr/share/doc/tapkvm-*/`), the Windows zip and the release assets.
```bash
cargo xtask sbom -o dist/prod/sbom.cdx.json      # = make sbom
cargo xtask sbom --check dist/prod/sbom.cdx.json # structural self-check
```
It lists all crates of all platforms and features, so it is a superset of any single binary. Same `Cargo.lock` + `SOURCE_DATE_EPOCH` → same file.

## Admin page (Vue, `portal/`)

The admin page and the Wi-Fi setup page are a Vue project in `portal/` (D225). The build writes
static files into `crates/tapkvm-server/web/`. These files are **committed and compiled into the
server**, so a build of the server needs no Node.js, no npm and no network.

To change the page, you need the LTS version of Node.js (26.15 or later) with its npm. For the
browser tests, you also need Google Chrome.

```bash
brew install node@26                 # or the package from nodejs.org
scripts/build-portal.sh              # types, then the build into crates/tapkvm-server/web
scripts/build-portal.sh --check      # types, lint, tests, and the committed build is up to date
scripts/test-portal.sh               # the page in Chrome, from a test server
scripts/build-portal.sh --audit      # known vulnerabilities in the packages
```

- **To see a change immediately:** start `scripts/dev-server.sh`. Then run `TAPKVM_BOX=http://127.0.0.1:8081 npm run dev` in `portal/`.
- **Commit the output** in `crates/tapkvm-server/web/` together with the change in `portal/`. `scripts/check.sh` builds the page again and compares the files.
- **Packages:** `package.json` has exact versions, and `package-lock.json` has the hash of each package. No package can run a program at its installation (`portal/.npmrc`).
- **To update the packages:** run `npm outdated` and `npm install <name>@latest` in `portal/`. Then run the three scripts above. TypeScript stays at version 6 until `vue-tsc` and `typescript-eslint` can use version 7.
- **Licences:** the build collects the licence texts of all that the page contains. The box shows them at `/licenses.txt`.

## Dependency updates

```bash
source scripts/rust-env.sh
cargo xtask upgrade-deps       # bump every crate to its newest *stable* release
cargo update                          # refresh Cargo.lock
cargo build --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
docker compose -f docker/compose.test.yml up --build --abort-on-container-exit --exit-code-from tester
```
- Pre-releases are never chosen.
- To move to a newer Rust: edit `rust-toolchain.toml`, the `rust:` tags in `docker/*.Dockerfile`, and `rust-version` in `Cargo.toml`, then run the same checks.

## A build in 20 years (offline, reproducible)

```bash
scripts/vendor.sh --archive          # vendor/ + .cargo/config.toml + tapkvm-src-vendored-<ver>.tar.gz
docker save tapkvm-dev:1.100.1 | gzip > tapkvm-dev-1.100.1.tar.gz
```
Keep both archives with each release. To build later with no internet:
```bash
docker load < tapkvm-dev-1.100.1.tar.gz
mkdir tapkvm && tar xzf tapkvm-src-vendored-<ver>.tar.gz -C tapkvm && cd tapkvm
scripts/dev.sh cargo build --release --offline -p tapkvm-server
```
- The bridge firmware needs two more Rust targets. Install them while you have a network: `rustup target add thumbv6m-none-eabi thumbv8m.main-none-eabihf`.
- `vendor.sh` adds a section to `.cargo/config.toml` that points Cargo at `vendor/`. The rest of that file is in git.
- To go back to crates.io, run `git checkout .cargo/config.toml`.
