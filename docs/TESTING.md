# Testing TapKVM

## 1. Unit and in-process integration tests (no hardware, no network, no root)

```bash
source scripts/rust-env.sh
cargo test --workspace                    # unit + integration + robustness tests, ~10 s
cargo test -p tapkvm-server tests::          # just the integration suites below
scripts/check.sh                          # the same, plus fmt, clippy, scripts, CSS
```

`check.sh` runs its stages and the test binaries side by side, at about 90 % of the machine (`scripts/lib/load.sh`: threads, free memory, disk and load are measured on each run, and each job type's real memory peak is kept for the next one). `--jobs N` caps how many run at once (`--jobs 1`: one after another, as `cargo test` does), `--max-load F` sets the share of the threads to aim for (default 0.9); `build-all.sh`, `test-distros.sh` and `release.sh` take the same two options. The unit tests go through `scripts/lib/run-tests.sh`, which runs exactly the test binaries `cargo test --workspace` would (and the doc tests), each from its crate's folder, and prints the results in a fixed order with every failing binary named. `check.sh` also lints the client's test tools without the window (`cargo clippy -p tapkvm-client --no-default-features --features test-tools`, D144).

**Test seams for what a container can't provide** (all in test builds only): `fsprobe::hang(prefix)` makes every folder under a prefix wait like a share whose server went away, until the guard is dropped; `recording::force_wear(prefix)` makes folders count as on a system disk that wears out (the accepted-risk question); `testtmp::need_tool` fails a test whose tool is missing and says what to install, `testtmp::skip_hardware` is the only allowed skip. The Docker suite gets the wear question from `serve --simulate-disk-wear` (development builds only).

**In-process integration suites** (`crates/tapkvm-server/src/tests/`). They build a full `App` with an in-memory DB and netd off (`tests/mod.rs`):

| Suite | Drives | Covers |
|---|---|---|
| `tests::api` (52) | The real axum router via `tower::oneshot` + `MockConnectInfo` | Public vs admin endpoints, login errors and **rate limiting**, **CSRF**, viewers refused on the web, **elevation** gate and drop, root-level endpoints (elevation, then 503 without netd), **TOTP** enrol/login/replay/disable/CLI reset, last-admin and self protection, disable/reset revokes tokens, clients and **single-use pairing**, device revocation, logout, settings validation and supervisor notification, audit verify/CSV, log download order, stream-token scope, 404s and embedded GUI |
| `tests::stream` (11) | Real TCP listener + tokio-tungstenite | Handshake; **GOP replay** from the last keyframe; live audio; invalid token; web cookie refused; **pre-auth stats tolerated** (regression); other pre-auth messages refused; stream tokens single-use; ping/pong and pushed status; admin kick; server-full; **slow viewer skips to the next keyframe** |
| `tests::supervisor` (5) | `input::run` with a scripted **fake `gst-launch-1.0`** (stream / silent / die modes) | Lock + codec string from the SPS; **stall → unstable → lost → failure recorded → recovery → failures reset**; crashed pipeline restarted with its error recorded; **3 viewers join → quality level 1 → pipeline restarted at 4 Mbit/s**; admin pin → 720p; simulated signal loss is *not* counted as a failure |
| `tests::perms` (25) | Router, two or more signed-in users | Groups and permissions (D49, D60): seeded groups, existing roles migrated, every permission enforced, **nobody grants what they don't hold**, acting on an account with more permissions refused, password change ends other sessions, one-time sign-in codes |
| `tests::ops` (28) | Router + fake root helper | Recording, metrics token, alerts, backups, own TLS certificate, client updates, shares, connected devices, session times, security checks and their fixes |
| `tests::ha` (7), `tests::kvm` (14), `tests::plain` (1), `tests::terminal` (6) | Router, real sockets where needed | Home Assistant logins and RTSP rules; remote keyboard/mouse settings, lock and HID reports; unencrypted LAN video token flow and view-only rule; web terminal rules, kernel-module rules, port clashes |
| `tests::access` (4) | The route table itself | **Every route has a permission guard or a written reason to be public; every changing route is audited**; `docs/ACCESS.md` matches (regenerate: `TAPKVM_REGEN_ACCESS=1 cargo test -p tapkvm-server access_matrix`) |
| `tests::consistency` (49) | Source and docs as text | Every route is in `docs/PROTOCOL.md`; every decision cited in code exists; every element id the scripts use exists once in the page |
| `tests::interactions` (2) | Router, firewall rules, VNC sign-in | Features that meet (D137): **no two services share a port, from any page**, the firewall opens and closes with them; **the required authenticator against the app token, VNC and the admin page at once** |
| `tests::lifecycle` (5) | The command line's entry (`init`, `factory-reset`), signed packages, the router with a fake root helper | **No default hotspot password** (random, kept, replaced, refused when too short); factory-reset refusals and run; staging refuses unknown signers, older versions, missing or broken binaries and leaves nothing behind; the install channel; the update and firewall pages (elevation, audit, the helper's refusals) |
| `tests::upgrade` (8) | Database files of 1.0.0 and 1.0.10 (`tests/fixtures/`, built by `make.py` from each release's schema) | **Old databases open and migrate**; damaged files fall back and are kept; concurrent audit appends keep one chain; the chain across prune, restore and roll-back; **a kill at every step of a flush** loses at most that flush; the states a power cut leaves behind (an empty checksum, a half-written file) load the newest complete save (D142) |
| `tests::vnc` (10), `tests::jobs` (12), `tests::tools` (13), `tests::golden` (3), `tests::soc2` (1) | VNC over duplex streams and TLS; scheduled jobs; tool runners; pinned pipeline commands; SOC 2 evidence | Partial messages and oversized lengths end a session cleanly; jobs over a mocked clock; `docs/SOC2-EVIDENCE.md` stays current |

| `tests::admin_cli` (5) | `tapkvm-server admin …` in process | The command line against a stopped server (edits under the data lock, saved verified) and a running one over the real control socket |
| `tests::api_more` (17), `tests::api_settings` (22), `tests::api_system` (15) | Router + fake root helper | Storage locations, USB drives and shares, Security checks fixes, status, logs and the audit export; settings pages and updates; the root-helper pages (Wi-Fi, hotspot, reboot and save, diagnostics, restore, SSH, Linux users, files): success, what reaches the helper and the audit trail, and each refusal |
| `tests::background` (20), `tests::netd_extra` (50) | Fake root helper, scripted programs, local TCP/UDP/TLS collectors; a temporary root for system files | Background jobs; the root helper's checks and fixes, never touching the real system |
| `tests::protocols` (8), `tests::shells` (3), `tests::viewer` (4) | Real TCP listeners | RTSP in every session state, VNC through TLS; web terminal and serial console sessions; power control, preview sign-in and control ending over the viewer WebSocket |
| `tests::web_guards` (7) | The page's source | Class-wide admin page guards (1.0.14): inserted text is escaped, timers are named and cleared, destructive actions ask first, elevated downloads unlock first, every control carries the permission its route needs, handlers on static elements are added once |

**The admin page's JavaScript** (`tests::js`, 51 tests, some of them property tests over thousands of random layouts and arrivals): `web/pure.js` holds the helpers that touch neither the page nor the network (HTML escaping, formatters, the package-name rule, the keyboard mapping for remote control). `cargo test` runs that file in a JavaScript engine written in Rust, so there is still no Node anywhere (D68). New helper → new case in `src/tests/js.rs`. Code that needs a page is covered by the static checks in `tests::consistency` and by hand against the test server (§2).

**Unit tests next to the code** also cover the command line (`cli.rs`: assignments, staging, argument shapes), the helper protocol (`netctl.rs`: request names on the wire, older servers, failing fast without a helper), what the root helper refuses before running anything (`netd/`), private files and name rules for shares (`netd_shares.rs`), Remote Desktop sign-in (`rdp.rs`: password, permission, authenticator code used once) and the audio state tracker (`audio.rs`).

**Coverage report** (optional and slow: a second, instrumented build). CI runs it on every push (job `coverage`: the HTML report is an artifact of the run, the per-file table is in the run's summary). Locally:
```bash
scripts/bootstrap.sh --with-coverage      # once: cargo-llvm-cov (pinned) + the compiler's llvm-tools
scripts/check.sh --quick --coverage       # tests with coverage
xdg-open ~/.cache/tapkvm/logs/coverage/html/index.html    # per-line report; table in summary.txt next to it
```
It measures the unit and in-process suites only. **The gate (D142): at least 93 % of lines**: `check.sh --coverage` and CI's `coverage` job fail below it. 2026-12-15, 1.0.15: **93.4 % of lines** (50 156 lines, 3 289 missed), 92.3 % of functions; per crate: server 93.3 %, client 94.4 %, pkg 96.6 %, hid-proto 97.8 %, proto 91.1 % (1.0.14: 93.8 %; 1.0.13: 74 %; 1.0.12: 73 %; 2026-12-11: 68 %). The rise came from tests through seams, not exclusions: the root helper runs its commands through a scripted runner, the command line and `serve` run in-process, the client talks to an in-process fake server.

Left out of the number: vendored crates (`third_party/`), `xtask`, the fuzz targets, the test files themselves (`src/tests/`, `crates/*/tests/`), and **only these hardware and display layers** (`*_sys.rs`, 328 lines, 0.7 % of the measured code), which need a device or a screen and are kept as thin as possible:

| File | Lines | What only real hardware runs |
|---|---|---|
| `crates/tapkvm-client/src/gui/gui_sys.rs` | 107 | opening the native window, and the sound output stream (eframe, cpal) |
| `crates/tapkvm-client/src/gui/shots_sys.rs` | 32 | the real window the documentation screenshots are drawn in (debug builds) |
| `crates/tapkvm-server/src/capabilities_sys.rs` | 46 | the kernel's device-event socket (netlink), which tells the hardware probes to look again |
| `crates/tapkvm-server/src/hwtrust/tpm_sys.rs` | 27 | the TPM character device |
| `crates/tapkvm-server/src/netd_gpio_sys.rs` | 116 | GPIO character-device ioctls |

A new file may join this list only if it is hardware or display I/O with no logic of its own; the logic stays outside and is tested.

| Area | What is covered |
|---|---|
| `tapkvm-proto` | Frame header round-trip, error cases, JSON control shapes, codec strings |
| `annexb.rs`, `ogg.rs` | Access-unit splitting (byte-by-byte = whole buffer), Ogg page/packet parsing incl. spanning pages |
| `quality.rs` | Ladder caps (1080p30/720p60), **aspect ratio preserved for 16:10 / 5:4 / 4K**, no upscaling, even sizes, join → immediate drop, leave → step up, sustained congestion, learned budget, blips ignored, pinned levels |
| `db/` | Users/devices/sessions, **user delete cascades devices and tokens**, TOTP columns, events, **audit chain tamper detection**, audit pruning anchor, **flush → verify → reload → corruption fallback to `.prev`**, data-dir lock |
| `auth.rs`, `totp.rs` | argon2id, tokens, rate limiting, RAM sessions, elevation, **idle timeout (refresh on activity; device tokens exempt)**, pairing single-use; **RFC 6238 test vectors**, window, replay |
| `hub.rs` | GOP replay, keyframe resets the cache, **GOP cache bounded**, audio not cached, viewers/sampling, status de-duplication |
| `netd_admin/` | OpenSSH key parsing + SHA256 fingerprints, option prefixes, **authorized_keys edits keep every other line verbatim**, path cleaning, passwd parsing, restore whitelist |
| `portal.rs` | Hotspot subnet, **redirect host parsing incl. IPv6 and injection refusal** |
| `control.rs` | Offline CLI commands, last-admin protection, audit entries |
| `edid.rs`, `v4l2.rs`, `pipeline.rs` | EDID checksums and refresh rates, timing parsing, pipelines per platform |
| Client `config.rs`, `tls.rs`, `ogg.rs` | Address normalisation **incl. bare IPv6** (`tapkvm_proto::normalize_address`, shared with the Android app), server store, fingerprint formats, Ogg CRC/pages |
| Android app (D157, D158): `android/src/live_tests.rs`, `mock_tests.rs`, `pairing_tests.rs`, `scan_tests.rs` | Built for the PC as well, so `cargo test` runs it. The stream without a network (answers, what reaches the decoder after a lost packet, keyframe requests, the frame rate) and **end to end against the client's stand-in box** (sign-in, the password only to the pinned certificate, a real H.264 picture decoded, the box's reason). The screens drawn at phone and tablet sizes, light and dark, tapped by their labels: nothing cut off, every entry reachable, Back's order, landscape while watching, sticky keys, control following the box, leaving ends the stream, the password forgotten, a different fingerprint refused. Pairing: links read or refused with the reason, the code sent only to the certificate in the QR code, QR codes read from screens, turned camera frames and large photos, the camera on only while the scanner is open |
| Robustness (`robustness_tests` modules) | Deterministic "poor man's fuzzing" on stable Rust, see §1a |

### 1a. Robustness tests and fuzzing

**Robustness tests** run with every `cargo test` (< 1 s in total). Each module has a tiny xorshift PRNG with a fixed seed, so failures reproduce exactly. Thousands of random and mutated-valid inputs are fed in, checking for no panics plus invariants:

| Module | Inputs | Invariants |
|---|---|---|
| `tapkvm-proto` `robustness_tests` | random/half-valid 16-byte headers; every `Control` variant with random strings (escapes, NUL, emoji); byte flips, truncations, splices of their JSON; 10 000-deep nesting | `FrameHeader::decode` error matches the defect, decode → encode → decode round-trip; `Control` JSON round-trip; whatever mutated JSON parses re-serialises to itself; deep nesting is an error, not a stack overflow |
| `tapkvm-server` `annexb::robustness_tests` | synthetic encoder streams (AUD/SPS/PPS/SEI, 1–3 slices, 3-/4-byte start codes), random bytes biased to `00`/`01`, mutations | one AU per picture; **same output for any chunking** of the pipe; every AU starts with a start code and contains a slice; `keyframe` ⇔ IDR slice present; ≤ 3 bytes buffered without a start code |
| `tapkvm-server` `ogg::robustness_tests` | valid Ogg/Opus streams paginated with 1–255 lacing values per page (packets spanning pages), garbage prefixes, random bytes with `OggS`, mutations | packets round-trip exactly; same output for any chunking; no empty packets; ≤ 3 bytes buffered without a capture pattern |
| `tapkvm-client` `ogg::robustness_tests` | random Opus packets around the 255-byte lacing boundaries | an independent strict reader validates every page CRC, sequence number, granule position and the packet bytes |
| `tapkvm-server` `fuzz::tests` (D137) | the fuzz targets below, with valid seeds, every truncation of them, bit flips and random bytes (2 000–4 000 inputs each) | no panic; RTSP framing gives the same requests for any split; a refused backup writes nothing; no unsigned package opens; adapter names are never empty; RDP pointer positions stay within 0–1 |

Known bugs found by these tests are kept as `#[ignore]`d tests named `known_bug_*` (run them with `cargo test -- --ignored`); remove the `#[ignore]` with the fix.

**Coverage-guided fuzzing** (`fuzz/`, cargo-fuzz + libFuzzer) needs a nightly toolchain and is not part of the workspace (`exclude = ["fuzz"]`; own `fuzz/Cargo.lock`). The std-only parsers are compiled straight from their sources via `#[path]`; the rest call `tapkvm_server::fuzz` (`crates/tapkvm-server/src/fuzz.rs`, built only with `--cfg fuzzing` or in tests), which is why the server is a library with a thin `main.rs` (D137).

| Target | Entry point | Asserts |
|---|---|---|
| `frame_header` | `FrameHeader::decode` | no panic; round-trip |
| `control_json` | `Control::from_json` (pre-auth WebSocket text) | no panic; round-trip |
| `annexb` | `AnnexBParser` (1st byte = pipe chunk size) | no panic; chunking-independent output; AU invariants |
| `ogg` | `OggParser` (1st byte = pipe chunk size) | no panic; chunking-independent output |
| `vnc_client_messages` | `vnc::read_message` loop, then the pixel-format writer and key mapping | no panic; an accepted pixel format writes exactly its bytes per pixel |
| `rtsp_request_and_interleaved` | `rtsp::next_input` (requests and `$` packets, 1st byte = split size), then transport, Digest and nonce checks | no panic; same requests for any split |
| `rdp_input` | IronRDP fast-path input decode, `scancode_to_code`, `normalise` | no panic; positions within 0–1 |
| `backup_header` | `backup_crypt::read_header` and `decrypt` with a key that doesn't fit | no panic; nothing written when refused |
| `update_package_header` | `tapkvm_pkg::open` with a zero key | no panic; never opens |
| `ch9329_reply` | `kvm::adapter::probe_reply` for CH9329, the bridge and the gadget | no panic; no empty adapter name |
| `client_ogg` | the client's Ogg/Opus writer read back by the server's Ogg reader | packets come back unchanged |
| `api_json_bodies` | every admin API body type, setting validators, password and name rules | no panic |

**Findings (2026-12-13, 60 s per target):** the RDP input header underflow in IronRDP (fixed in the vendored `ironrdp-pdu`, D137) was found by the seeded run before libFuzzer started; in the 60-second runs `client_ogg` showed that the server's Ogg reader drops an audio packet beginning with `OpusHead`/`OpusTags` (headers are recognised by content so an encoder restart is followed; one 20 ms frame at odds of 1 in 2⁴⁸ for real Opus): kept by design, excluded in the target. The other seven found nothing.

```bash
source scripts/rust-env.sh
rustup toolchain install nightly --profile minimal     # once, into ~/.cache/tapkvm/rust
cargo install --locked cargo-fuzz@0.13.2               # once
cd fuzz
cargo +nightly fuzz list
cargo +nightly fuzz run annexb -- -max_total_time=60   # or: make fuzz (60 s per target)
cargo +nightly fuzz run annexb artifacts/annexb/crash-…   # reproduce a finding
```
- cargo-fuzz keeps its corpora and findings in `corpus` and `artifacts` folders under `fuzz/`; `fuzz/.gitignore` keeps them out of git. Turn every finding into a robustness or regression test.
- CI runs each target for 30 s (`fuzz` job) on a dated nightly (`FUZZ_TOOLCHAIN` in `.github/workflows/ci.yml`), the same compiler every run, so a failure there is a finding (D142).

**What isn't unit-tested (and how it's covered instead):**
- `netd` Wi-Fi/hotspot and update/restore need systemd and NetworkManager, so they're tested on a Pi (§4);
- netd admin operations run for real in the Docker e2e suite (§3);
- the client's window is tested through egui's test harness, without a screen (menus, toolbar, dialogs, clicks); only the native window itself (`gui_sys.rs`) is checked by hand.

## 2. Local end-to-end (no Docker)

```bash
export TAPKVM_CONFIG=/tmp/tapkvm/none.toml TAPKVM_DATA_DIR=/tmp/tapkvm/data TAPKVM_RUNTIME_DIR=/tmp/tapkvm-run
$CARGO_TARGET_DIR/debug/tapkvm-server init --credentials-file /tmp/tapkvm/creds.txt
$CARGO_TARGET_DIR/debug/tapkvm-server serve --backend test --https-port 8443 --http-port 8080 --no-netd \
    --dev-http-port 8081 --simulate-input-drop 90:8 --simulate-audio-toggle 45
```

- **Browser:** `https://localhost:8443`. `http://127.0.0.1:8081` is a loopback-only dev listener for browsers that refuse self-signed certificates.
- **Client:** `cargo run -p tapkvm-client` opens the window: *Add by address* `127.0.0.1:8443`, accept the certificate and sign in.
- **Test client** (never released, D144), for scripted checks:
  ```bash
  cargo build -p tapkvm-client --features test-tools --bin tapkvm-test-client
  TAPKVM_CLIENT_CONFIG=/tmp/tapkvm/client.toml $CARGO_TARGET_DIR/debug/tapkvm-test-client add 127.0.0.1:8443 --trust --user …
  ```
  then `$CARGO_TARGET_DIR/debug/tapkvm-test-client record --duration 10 --summary-json`.

**Fault injection** (`serve --help`):

| Flag | Simulates |
|---|---|
| `--simulate-input-drop PERIOD:DUR` | HDMI signal loss |
| `--simulate-stall PERIOD:DUR` | Frames stop while the pipeline stays up |
| `--simulate-audio-toggle SECS` | I2S wires unplugged/replugged |
| `--simulate-uplink-kbps N` | Weak Wi-Fi uplink |
| `--simulate-disk-wear` | Every folder outside memory counts as on a disk that wears out (the accepted-risk question for recordings) |

These flags exist only in builds with the `dev-tools` feature (`scripts/dev-server.sh` builds with it; production builds refuse them).

Unix socket paths must be shorter than 108 bytes, so keep `TAPKVM_RUNTIME_DIR` short.

## 3. Docker end-to-end suite (the main integration test)

```bash
docker compose -f docker/compose.test.yml down -v   # start from empty volumes
docker compose -f docker/compose.test.yml up --build --abort-on-container-exit --exit-code-from tester
```

It runs a real `tapkvm-server serve` (test pattern) and `tapkvm-server netd` (root), plus a tester container with `tests/e2e/e2e.sh`. Faults are injected throughout: HDMI loss every 30 s, audio toggle every 12 s, uplink capped at 10 Mbit/s.

**The checks** (the count is printed at the end of a run):
1. public API, login, CSRF, viewer refused on the web; a weak password asks first, a too-short one stays refused;
2. elevation by password; TOTP enrolment, sign-in, replay rejection; TOTP-off needs elevation;
3. clients, pairing (single use), device tokens can't use admin APIs, device revocation;
   - **3b:** background polls don't keep a session alive; changes made on the pages survive a save and a restart;
4. **root helper for real:** Linux users, SSH key add/list/download/remove, keygen, file manager (mkdir/upload/no-overwrite/list/download/folder-as-tar/rename/protected paths/delete; **viewing**: a range gives 206 with the right bytes, past the end 416, HTML served as plain text, `..` and sealed files refused), backup contents, diagnostics, full log download;
   - **4b–4c:** recovery codes, sessions, scheduled backups, recording (and viewing a range of it), metrics, alerts; Home Assistant RTSP read by ffmpeg and the status card through a real Mosquitto;
   - **4e, accepted risks:** recording on a wearing disk asks (`409 risk_required`), goes ahead once accepted, is listed, asks again after a reset; a weak password; unencrypted alert and audit destinations; `risk.accepted` and `risk.reset` in the audit trail;
   - **4d, newer features:** cipher order (ChaCha20 negotiated when chosen), built-in groups and an operator who can't promote themself or read the audit trail, unencrypted video off by default and failing its security check while on, AI crawlers refused, the settings command line (stage, revert, commit, limits), Remote Desktop answering on its port and choosing TLS over NLA, **a real shell through the web terminal** (command output, window size, used token refused), kernel-module rules, the security checks with the root helper's facts, shares; recordings and scheduled backups into a share or USB drive that isn't mounted refused, a share in use kept;
5. **admin CLI** over the root-only socket: status, users, TOTP reset, pair, audit verify, flush; offline edits refused while the server runs;
6. **three concurrent test clients (`tapkvm-test-client`) for 40 s:** quality steps down for 3 viewers on 10 Mbit/s; each receives video and audio, sees HDMI loss *and* recovery, sees audio unplug *and* replug, and never disconnects;
7. the audit chain verifies, and the key actions are present.
8. form fields (item 16 GF9): the sign-in rules and session times at the edges of the limits their routes send (kept, refused one beyond, put back), the keep-awake and typing pause (any whole number in range, `null` = the default, out of range refused with the field named), and a sign-in name with spaces around it.

Exit code 0 means everything passed. CI runs it on every push (`.github/workflows/ci.yml`).

## 4. On the hardware (can't be containerised)

First the two scripts, from the PC, after every deploy (and after a reboot):

```bash
scripts/pi-smoke.sh <user>@<host>              # health + a real 10 s stream session, ffprobe-checked
scripts/pi-smoke.sh <user>@<host> --no-stream  # health only, changes nothing
```

`pi-smoke.sh` checks the services, HDMI input, hardware-encoder errors in the kernel log, server warnings since start, power, temperature and memory over SSH. The stream test (`tapkvm-test-client`, built with `cargo build -p tapkvm-client --features test-tools --bin tapkvm-test-client`, or named by `TAPKVM_TEST_CLIENT_BIN`) signs a temporary app device in with a pairing code (certificate fingerprint taken from the device over SSH), records video and audio, decodes the video with `ffprobe`, and revokes the device again; the audit trail shows all three steps.

To test encoders on any machine (PC GPUs, a board's video engine), with TapKVM's exact pipeline:

```bash
scripts/encoder-test.sh                    # every encoder GStreamer has here
scripts/encoder-test.sh nvenc va x264      # only these
TAPKVM_BIN=/usr/local/bin/tapkvm-server scripts/encoder-test.sh   # on a device (needs ffprobe there)
```

Then by hand, on each board type:

| Check | How | Expected |
|---|---|---|
| Power | `vcgencmd get_throttled` while streaming | `0x0` |
| Capture | Dashboard / `sudo tapkvm-server admin status` | input `locked`, 1920×1080 @ 30 (or 25 after the D3 fallback) |
| Pipeline | `tapkvm-server pipeline` | `v4l2src … io-mode=dmabuf … v4l2h264enc` (Pi ≤ 4) |
| Unplug HDMI for 10 s, replug | viewers + log | "No HDMI signal" overlay, then recovery within ~2 s of replug |
| Change source resolution | log | `HDMI source mode changed`, picture continues |
| Audio | connect / disconnect I2S wires | "No audio" ↔ audio within ~5 s |
| 3–4 viewers on Wi-Fi | Dashboard → Stream | stays 1080p if it fits, otherwise steps down; back up when viewers leave |
| Wi-Fi loss | switch the router off for 3 min | hotspot `TapKVM-Setup-…` after 2 min; reconnects when the router returns |
| Hotspot onboarding | join hotspot from a phone | captive page opens, network list, connect works; a wrong password shows an error after the hotspot returns |
| Power cut | pull power mid-stream, boot | DB loads (or falls back to `.prev`), audit chain verified |
| Latency | film a stopwatch on the source + viewer | typically 150–300 ms on a LAN |
| Share TapKVM can't write | an NFS export with the default `root_squash`, chosen for recordings | starting refuses at once: "not writable by the tapkvm user (uid …)", naming `all_squash,anonuid=…`. The Docker suite can't test this: its server runs as root, which may write anywhere; `writable_for` and the root helper's folder tests cover it |
| Hung share | recordings and backups on an NFS or SMB share, then switch the share's server off and open System → Storage & backup | the page answers within ~3 s with "folder not answering"; the live preview and other pages keep working. The Docker suite can't test this (no share that hangs); the unit and API tests fake one with `fsprobe::hang` |
| Accepted risk on the device | start a recording into a folder on the SD card or eMMC | the page asks with the reason and an "I understand the risk" box; after accepting, it records; Settings → Security → *Accepted risks* lists the folder and *Reset* makes it ask again |

## Every supported distribution (D142)

The list is `scripts/lib/distro-images.txt` (a test checks it against `distros/*/os.toml` and `docs/PLATFORMS.md`). `scripts/test-distros.sh [image…]` (also `scripts/check.sh --distros` and CI's `distros` matrix) runs on each:

| Step | What it checks |
|---|---|
| unit | every test binary (static musl builds, made once) on an image prepared by the installer's own checks and package step, plus iptables and util-linux; no network; own network namespaces allowed. Every binary runs; all failures are listed; any skipped test fails the step. The binaries run from `$TAPKVM_CACHE/musl-tests`, which holds only them and the programs they start (`list.txt`, `bins.txt`), mounted away from where they were built, as in CI (built in one job, run in another). The client's part is its window-less module tests (config, net, ogg, record, tls), built with `--no-default-features --features test-tools`: a test finds `tapkvm-server` beside itself (`crates/tapkvm-server/tests/common/program.rs`), not by its build path |
| packages | our .deb (Debian, Ubuntu) or .rpm (Fedora, Rocky, Alma) installed with its dependencies, the binaries report the release version, then removed; on Arch the update package is checked and unpacked as a device does, plus the client tarball |
| upgrade | the previous release installed, settings and data written, upgraded, both kept (.deb and .rpm). With `--prev`, also `packaging/test-client-upgrade.sh`: the 1.0.14 viewer package, set up as a Pi screen with a trusted stand-in box, becomes `tapkvm-client` through the package manager and through its own updater, keeping its settings, trusted box and full screen at login; the 1.0.14 headless `tapkvm-client` package upgraded retires its TV box service and account (D144). From a release with a `tapkvm-client` package (1.0.15 and later) it upgrades that client, set up as a Pi screen, and checks the version goes up and the settings, saved box and full screen at login are kept (D152). The previous release is the newest one lower than the build's version (`scripts/lib/prev-release.sh`, the same in CI); with none, the upgrade is skipped |
| installer | `scripts/test-installer.sh`: OS detection and the package step (`TAPKVM_SETUP_STOP_AFTER_PACKAGES=1`); unsupported systems refused with their reason |

**Which packages:** `scripts/check.sh --distros` runs `scripts/test-distros.sh --pkgs build`: it builds this commit's x86-64 server and client (`scripts/build-all.sh linux-x86_64`, used again when already built from this clean commit), packages the .deb and .rpm in a temporary folder and tests those; the installer step and the Arch step use the same build (D146). Run by hand without `--pkgs`, it takes the newest `dist/release/<version>` folder, which before a version bump is the published release, so name the folder (`--pkgs dist/release/<version>-snapshot.<commit>`) or use `--pkgs build`.

No systemd image is needed: no step needs running services. The server on ARM is tested on the real Pis.

**The Linux client on older systems (D153):** `scripts/test-client-floor.sh` (also `scripts/check.sh --distros` and CI's `client-floor` job) runs on systems older than the supported list, from `scripts/lib/client-floor-images.txt`: Amazon Linux 2, Ubuntu 18.04 and 20.04, Rocky Linux 8 (x86-64 and ARM64), Debian 10 (ARM64 and ARMv7). On each the main client package must be refused, and `tapkvm-client-compat` (linked for glibc 2.17) installs, reports the version under both names, runs the full-screen launcher and is removed (`packaging/client/test-old-system.sh`); the system's glibc must be older than 2.35. ARM runs under qemu: `scripts/lib/qemu.sh` checks the kernel's binfmt entries first (enabled, with the F flag so they work in containers) and names the fix, `scripts/bootstrap.sh` installs qemu (`qemu-user-binfmt`, `qemu-user-static`), CI uses Docker's `setup-qemu-action`. `scripts/package.sh verify-deb arm64` and the other foreign install tests check qemu the same way.

**No test passes by skipping.** A test that runs a tool fails when it is missing and says what to install (`testtmp::need_tool`); only missing hardware may skip (`testtmp::skip_hardware`, recorded in `TAPKVM_TEST_SKIPS`), and `scripts/check.sh`'s full run fails then. The full run also runs the ignored test (it needs the internet).

## Shell scripts

Each runs in `scripts/check.sh` (the uninstaller only with `--e2e`, as it needs Docker), and on its own:

| Test | What it covers |
|---|---|
| `scripts/lib/check-attribution.sh` | no tool or assistant attribution in tracked files, commit messages, authors or tags (D139; also CI and the `commit-msg` hook) |
| `scripts/lib/test-install-env.sh` | installer choices kept between runs, the command line wins, the file is read as data; SD-card protections only on flash (D134) |
| `scripts/lib/test-update-apply.sh` | `update-apply.sh` with stand-ins for `systemctl` and `curl`: a good update (binary, restart, health on the configured address, links, pruning), a failed one rolled back with the database copy, a rollback that fails too, a manual rollback, an IPv6 listener (D137) |
| `scripts/lib/test-dist.sh` | The dist/ layout (`scripts/lib/dist.sh`, D142) in a throwaway folder: platform names both ways, the paths, a correct layout passing, and each fault named: the per-target folders and the packages folder of the old layout, stray files, a binaries folder with checksums but no binaries (or a listed binary missing), a package of another version (the old 1.0.0 dev packages), a release file outside its `SHA256SUMS`, a release folder without a signed list; and no script, CI file or crate still uses an old path. Also which servers and clients `scripts/build-all.sh` builds for each name (`linux-x86_64`: the PC's server and client; `pi-3`: the ARM ones; a target name: that server only; nothing: everything), with `TAPKVM_BUILD_PLAN_ONLY=1`, and that `check.sh --distros` tests this commit's own packages (D146); and that no script, CI file, crate or `deny.toml` names an Intel or universal macOS target, set or disk image again (D147). `check.sh` also runs `dist_check` on the real `dist/` |
| `scripts/lib/test-docs.sh` | `scripts/lib/check-docs.sh` (run by `check.sh` on every tracked Markdown file) in a throwaway repository: correct docs pass; a missing link target, a missing `#anchor`, a missing image, a missing script named in code or as a command, old dist/ paths, a `--flag` after a `scripts/<name>.sh` command that the script doesn't parse or its `--help` doesn't list (or a script with no `--help`), and a version in README or HANDOVER prose that isn't the workspace's are each caught and named; placeholders (`<id>`, `*`, `YYYY-MM-DD`), web links, device paths and link-like text in code are left alone; `CHANGELOG.md` and `docs/devlog/` get only the link check; vendored `third_party/ironrdp-*` files are skipped (D142) |
| `scripts/lib/test-release.sh` | `release.sh` in a throwaway repository: the snapshot folder name for a clean and a changed tree, an untagged release build refused, and a tagged one reaching the binaries (D142; a clean-tree snapshot once ended the script without a message); `scripts/macos-release-files.sh` names the Apple Silicon disk image as the release lists it, and nothing else, stops at a set without its disk image, and refuses an Intel or universal set (D147) |
| `scripts/lib/test-uninstall.sh [image]` | `uninstall.sh` in a clean container: nothing installed, a normal uninstall (data and user kept, other files untouched), `--purge`, refusal for a `.deb` install and for non-root, and a system without `systemctl` (D137) |
| `packaging/client/test-kiosk.sh` | the client's full-screen launcher (`tapkvm-client-kiosk`) |
| `scripts/lib/test-qemu.sh` | `scripts/lib/qemu.sh` with fake binfmt entries: platform names to qemu names, this machine's own processor needing nothing, an entry enabled with F passing, a missing, disabled or F-less entry refused with the fix named; bootstrap installs qemu, the foreign-container scripts check it, CI sets it up (D153) |
| `scripts/lib/test-attribution.sh` | which commit messages and file names `check-attribution.sh` refuses, and which ordinary words it lets pass (D139, D140) |
| `scripts/lib/test-watchdog.sh` | the installer's hardware-watchdog step with a mocked `systemctl`: a value systemd already uses is left alone, an off watchdog gets a 60 s drop-in and asks for a reboot, a second run changes nothing, PCs and boards without `/dev/watchdog0` are skipped, `daemon-reexec` never runs (D142) |
| `scripts/lib/test-shells.sh` | Oh My Zsh and its two plugins against local git repositories standing in for upstream: the first run installs the newest commits, the next run takes new upstream commits and keeps the plugins, nothing new says "up to date", an unreachable upstream leaves the installed one with a warning, the report names the commits (D88) |
| `scripts/lib/test-brew.sh` | which Homebrew release is taken, against a local git repository: the highest x.y.z tag in version order (4.10.1 over 4.9.0), pre-releases and other tags ignored, a new release seen on the next look, an unreachable repository fails with no answer (D86) |
| `scripts/lib/check-macos.sh` | the server, the client and the release tool compile for macOS (`cargo check --target aarch64-apple-darwin` in the build image, zig compiling the C and C++ parts; nothing linked, which needs Apple's SDK); any warning fails it, as does any in check.sh's Windows compile check (D143). Run by `scripts/check.sh --e2e` and CI's cross job; 1.0.15's server didn't compile for macOS and nothing on Linux noticed |
| `scripts/lib/test-ci.sh` | the GitHub workflows, read only: every workflow parses; the test job runs `scripts/check.sh` (from 1.0.14 to 1.0.15 it only installed tools and passed); the release waits for every job that builds or tests; every job has a time limit and every action is pinned to a full commit; the development build has its own job; every `.gitleaksignore` entry names a commit, file and rule of this repository, under a comment with the reason; every job starts with the SHA-256 checkout, none with `actions/checkout`; every job that runs `scripts/check.sh` installs shellcheck 0.11.0 checked by its sha256, not the runner's 0.9.0, and fetches the whole history (a shallow clone fails the `.gitleaksignore` check with that reason); macOS: `macos-arm64` (Apple Silicon, D147) is the only macOS job and is skipped only by the repository variable `MACOS_BUILT_LOCALLY`, and the job `macos` the release waits for passes only when that build succeeded or the variable is 1 (its script is run with each outcome, also `abandoned`, when GitHub gave the build no runner, which must fail and say so, D151); the release job's condition is evaluated and must be false when a job it needs ended abandoned; a Linux job runs `scripts/lib/check-macos.sh`; the macOS build makes no server, and neither the Windows builds nor the development build make a `tapkvm-server.exe` (D143: the server is released for Linux only). Needs Python's YAML module (`scripts/bootstrap.sh` installs it) |
| `scripts/lib/test-load.sh` | `scripts/lib/load.sh` on fake machines (2 to 64 threads, little and much memory, cgroup limits, macOS's tools): the plan, the start gate, `--jobs` and `--max-load`, real jobs side by side with a failure named and peaks recorded |

`scripts/lib/pkg-cache.sh` (sourced by `test-distros.sh` and `test-installer.sh`) keeps downloaded distribution packages in one Docker volume per package family and release, so the distribution tests don't fetch them again; package lists are fetched fresh every run. `TAPKVM_PKG_CACHE=0` turns it off.
