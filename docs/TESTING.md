# How to test TapKVM

## 1. Unit and in-process integration tests (no hardware, no network, no root)

```bash
source scripts/rust-env.sh
cargo test --workspace                    # unit + integration + robustness tests, a few minutes
cargo test -p tapkvm-server tests::          # just the integration suites below
scripts/check.sh                          # the same, plus fmt, clippy, scripts, CSS
```

`check.sh` runs its stages and the test binaries side by side, at about 90 % of the machine. `scripts/lib/load.sh` measures the threads, free memory, disk and load on each run. It keeps the real memory peak of each job type for the next run. `--jobs N` sets the maximum number of jobs that run at the same time (`--jobs 1`: one after another, as `cargo test` does). `--max-load F` sets the share of the threads to use (default 0.9). `build-all.sh`, `test-distros.sh` and `release.sh` take the same two options.

**Time limits.** Each stage of `check.sh` has a time limit (`stage_limit` in the script), from 30 minutes to 8 hours. The limits are far above what a stage needs with an empty cache on a busy computer. At the limit, `check.sh` stops the stage and all its processes. The other stages go on. The run fails, and the output names the stage and its limit.

On a slow computer, `TAPKVM_LIMIT_FACTOR=2 scripts/check.sh` makes each limit two times as long (a whole number, 1 to 99). The time that the computer sleeps does not count.

Ctrl-C stops all stages with their processes, and the output names the stages that ran. A process that does not end gets 30 seconds, then it is killed. A stage that starts containers removes them in an `EXIT` trap.

The unit tests go through `scripts/lib/run-tests.sh`. This script runs exactly the test binaries that `cargo test --workspace` runs (and the doc tests), each from the folder of its crate. It prints the results in a fixed order and names each binary that fails. `check.sh` also lints the test tools of the client without the window (`cargo clippy -p tapkvm-client --no-default-features --features test-tools`, D144).

**Test seams for what a container cannot supply** (all in test builds only):
- `fsprobe::hang(prefix)` makes each folder under a prefix wait like a share whose server went away. The folders wait until the guard is dropped.
- `recording::force_wear(prefix)` makes folders count as on a system disk that wears out (the accepted-risk question).
- `testtmp::need_tool` fails a test if its tool is missing, and tells what to install.
- `testtmp::skip_hardware` is the only skip that is permitted.

The Docker suite gets the wear question from `serve --simulate-disk-wear` (development builds only).

**In-process integration suites** (`crates/tapkvm-server/src/tests/`). They build a full `App` with an in-memory DB and netd off (`tests/mod.rs`):

| Suite | Drives | Covers |
|---|---|---|
| `tests::api` (54) | The real axum router through `tower::oneshot` + `MockConnectInfo` | Public vs admin endpoints. Login errors and **rate limiting**, **CSRF**, viewers refused on the web. The **elevation** gate and drop. Root-level endpoints (elevation, then 503 without netd). **TOTP** enrol/login/replay/disable/CLI reset. Last-admin and self protection. Disable and reset revoke tokens. Clients and **single-use pairing**, device revocation, logout. Settings validation and supervisor notification. Audit verify/CSV, log download order, stream-token scope, 404s and the embedded GUI |
| `tests::stream` (11) | Real TCP listener + tokio-tungstenite | Handshake. **GOP replay** from the last keyframe. Live audio. Invalid token. Web cookie refused. **Pre-auth stats tolerated** (regression). Other pre-auth messages refused. Stream tokens single-use. Ping/pong and pushed status. Admin kick. Server-full. **A slow viewer skips to the next keyframe** |
| `tests::streams` (7) | Real TCP listeners | A slow link with and without sound. The camera stream after a stall. Input as activity in the preview and the terminal. A permission change during a stream. Two playbacks |
| `tests::supervisor` (5) | `input::run` with a scripted **fake `gst-launch-1.0`** (stream / silent / die modes) | Lock + codec string from the SPS. **a stall, then unstable, lost, the failure recorded, recovery, and the failures reset**. A crashed pipeline restarts and its error is recorded. **3 viewers join → quality level 1 → pipeline restarted at 4 Mbit/s**. Admin pin → 720p. A simulated signal loss does *not* count as a failure |
| `tests::perms` (27) | Router, two or more signed-in users | Groups and permissions (D49, D60): seeded groups, existing roles migrated, every permission enforced. **Nobody grants a permission that they do not hold**. Actions on an account with more permissions are refused, and the attempts are in the audit trail. A password change ends other sessions. One-time sign-in codes |
| `tests::ops` (29) | Router + fake root helper | Recording, metrics token, alerts, backups, own TLS certificate, client updates, shares, connected devices, session times, security checks and their fixes |
| `tests::ha` (8), `tests::kvm` (14), `tests::plain` (1), `tests::terminal` (6) | Router, real sockets where necessary | Home Assistant logins and RTSP rules. Remote keyboard/mouse settings, lock and HID reports. Unencrypted LAN video token flow and view-only rule. Web terminal rules, kernel-module rules, port clashes |
| `tests::access` (4) | The route table itself | **Every route has a permission guard or a written reason to be public. Every route that changes data is audited**. `docs/ACCESS.md` matches (regenerate: `TAPKVM_REGEN_ACCESS=1 cargo test -p tapkvm-server access_matrix`) |
| `tests::deletes` (2) | The route table and the command list, and the router | **Everything that deletes, revokes or resets something has a line in one table**: permission, audit event, what the entry names, and what happens to references. A new delete without a line fails. The cheap ones run, and no table keeps the deleted user |
| `tests::consistency` (56) | Source and docs as text | Every route is in `docs/PROTOCOL.md`. Every decision cited in code exists. Every element id that the scripts use exists once in the page |
| `tests::interactions` (2) | Router, firewall rules | Features that meet (D137). **No two services share a port, from any page**, and the firewall opens and closes with them. **The required authenticator against the app token and the admin page at once** |
| `tests::lifecycle` (8) | The entry of the command line (`init`, `factory-reset`), signed packages, the router with a fake root helper | **No default hotspot password** (random, kept, replaced, refused when too short). Factory-reset refusals and run. Staging refuses unknown signers, older versions, missing or broken binaries, and leaves nothing behind. The install channel. The update and firewall pages (elevation, audit, the refusals of the helper) |
| `tests::upgrade` (19) | Database files of seven releases from 1.0.0 to the last one (`tests/fixtures/`, built by `make.py` from the schema of each release), and the `config.toml` of the last release | **Old databases open and migrate**, and end with the tables of a new one. A step that fails changes nothing (D260). Damaged files fall back and are kept. Concurrent audit appends keep one chain. The chain across prune, restore and roll-back. **A kill at every step of a flush** loses at most that flush. After a power cut (an empty checksum, a half-written file), the newest complete save loads (D142). **A step back**: the last release can use the database, the audit chain and the `config.toml` that this version wrote. A database and a `config.toml` of a later version open here. At each release, add that release to `make.py` and set `LAST_RELEASE`. A restore brings the video settings of a backup, and an older backup leaves those of this box |
| `tests::pipelines` (4) | `input::run` and `tapkvm-server pipeline` with fake GStreamer programs and a fake capture card | The printed command is the command that the supervisor starts, for each video setting and the measured speed. A server that runs gives its own command. The saved settings are only read |
| `tests::jobs` (13), `tests::tools` (13), `tests::golden` (3), `tests::soc2` (1) | Scheduled jobs, tool runners, pinned pipeline commands, SOC 2 evidence | Jobs over a mocked clock. `docs/SOC2-EVIDENCE.md` stays current |
| `tests::admin_cli` (10) | `tapkvm-server admin …` in process | The command line against a stopped server (edits under the data lock, saved verified) and a running one over the real control socket |
| `tests::api_more` (17), `tests::api_settings` (25), `tests::api_system` (15) | Router + fake root helper | Storage locations, USB drives and shares, Security checks fixes, status, logs and the audit export. Settings pages and updates. The root-helper pages (Wi-Fi, hotspot, reboot and save, diagnostics, restore, SSH, Linux users, files). The tests cover success, what gets to the helper, the audit trail and each refusal |
| `tests::background` (26), `tests::netd_extra` (51) | Fake root helper, scripted programs, local TCP/UDP/TLS collectors, a temporary root for system files | Background jobs. **Updates**: a job that was killed gets an end, and a slow job is not taken for a dead one. A damaged release is never the way back. Each end that is not "installed" gives one audit entry and one alert. The checks and fixes of the root helper, which never touch the real system |
| `tests::protocols` (3), `tests::shells` (3), `tests::viewer` (5) | Real TCP listeners | RTSP in every session state. Web terminal and serial console sessions. Power control, preview sign-in and the end of control over the viewer WebSocket |
| `tests::notices` (8) | Router + fake root helper | The bell (D161). A long action is a task that only permitted users see. Read and dismiss are for each user. Important events and jobs become alerts |
| `tests::hardening` (32) | Router, control socket, stream | The audit fixes of 1.2.0 (D175). Open codes end with the account, the password or the access. One user manager always stays. Rate limits for each IPv6 /64 network and for the tunnel. The command line for remote access. An action or an upload stays in the audit trail when the browser disconnects |
| `tunnel::tests` (34), `netd_tunnel::tests` (24), `tests::api_tunnel` (3) | The tunnel listener, the root helper with fake downloads, the router | Remote access (D159, D174) and the admin page over the internet (D185). Only the routes of the apps answer, and the admin page while its switch is on. The settings page and its refusals |
| `tests::help_text` (11) | The source of the page and the command line as text | The rules for the text that a user reads (D165) |

**The admin page** has three levels of tests (D225):

| Tests | How | What |
|---|---|---|
| `portal/src/**/*.test.ts` | Vitest, each page or component on its own with a box that the test plays | What a person sees, what the page sends, and what it does after a failure |
| `portal/src/guards/` | the source of all pages | One rule for each class of problem. A destructive action asks first. Each action has the permission that its route needs. Each field has a label, limits and marks for password managers. No text goes into the page as HTML |
| `portal/e2e/` (`scripts/test-portal.sh`) | Chrome, with the page from a real server and its content policy | Each page at three screen sizes, the addresses, the live preview with real video, the terminal and the Wi-Fi setup page |

`portal/src/lib/pure.js` has the helpers that touch neither the page nor the network. `cargo test`
runs that file in a JavaScript engine written in Rust and compares it with the rules of the server
(`tests::js`, D68). `tests::help_text` reads the texts of the pages, and compares the names of
pages and cards with those in the documents.

**Unit tests next to the code** also cover these parts:
- the command line (`cli.rs`: assignments, staging, argument shapes)
- the helper protocol (`netctl.rs`: request names on the wire, older servers, a fast failure without a helper)
- what the root helper refuses before it runs a command (`netd/`)
- private files and name rules for shares (`netd_shares.rs`)
- the audio state tracker (`audio.rs`).

**Coverage report** (optional and slow: a second, instrumented build). CI runs it for each release tag and pull request (job `coverage`). The HTML report is an artifact of the run, and the table for each file is in the summary of the run. Locally:
```bash
scripts/bootstrap.sh --with-coverage      # once: cargo-llvm-cov (pinned) + the compiler's llvm-tools
scripts/check.sh --quick --coverage       # tests with coverage
xdg-open ~/.cache/tapkvm/logs/coverage/html/index.html    # per-line report; table in summary.txt next to it
```
The report measures the unit and in-process suites only. **The gate (D142): at least 93 % of lines**. `check.sh --coverage` and the `coverage` job of CI fail below the gate.

2027-01-02, 1.8.0: **94.0 % of lines** (81 052 lines, 4 876 missed), 92.3 % of functions. For each crate: server 94.4 %, client 93.1 %, engine of the phone apps 88.8 %, iOS library 89.4 %, reach 93.9 %, pkg 96.9 %, hid-proto 92.5 %, proto 96.5 %.

Earlier numbers: 94.0 % in 1.7.1, 1.7.0 and 1.6.1, 93.6 % in 1.5.1, 93.4 % in 1.2.0 and in 1.0.15. Before that: 93.8 % in 1.0.14, 74 % in 1.0.13, 73 % in 1.0.12, 68 % on 2026-12-11.

The increase came from tests through seams, not from exclusions. The root helper runs its commands through a scripted runner. The command line and `serve` run in-process. The client talks to an in-process fake server.

These parts are not in the number: `xtask`, the fuzz targets and the test files (`src/tests/`, `crates/*/tests/`). Also not in the number: **only these hardware and display layers** (`*_sys.rs`, 328 lines, 0.7 % of the measured code). They need a device or a screen, and they are kept as thin as possible:

| File | Lines | What only real hardware runs |
|---|---|---|
| `crates/tapkvm-client/src/decode/vulkan_sys.rs` | about 67 | the graphics chip through Vulkan Video on Linux and Windows (from 1.6.1, not in the total above) |
| `crates/tapkvm-client/src/decode/v4l2_sys.rs` | about 400 | the calls of the kernel for the decoder of an ARM board. The order of the steps is in `v4l2.rs`, with tests on each system |
| `crates/tapkvm-client/src/decode/vaapi_sys.rs` | about 190 | the graphics chip through VA-API on Linux. What it tells the chip about each picture comes from `slices.rs`, with tests on each system |
| `crates/tapkvm-client/src/decode/d3d11_sys.rs` | about 250 | the graphics chip through Media Foundation and Direct3D 11. Only the Windows build has it, so the report never measures it |
| `crates/tapkvm-client/src/decode/videotoolbox_sys.rs` | about 40 | the lookup of the functions of VideoToolbox. It is built only for macOS, so the report never measures it. What uses the functions is in `videotoolbox.rs`, with tests on each system |
| `crates/tapkvm-client/src/gui/gui_sys.rs` | 140 | opening the native window, and the sound output stream (eframe, cpal) |
| `crates/tapkvm-client/src/gui/shots_sys.rs` | 32 | the real window the documentation screenshots are drawn in (debug builds) |
| `crates/tapkvm-server/src/capabilities_sys.rs` | 46 | the device-event socket of the kernel (netlink), which tells the hardware probes to look again |
| `crates/tapkvm-server/src/hwtrust/tpm_sys.rs` | 31 | the TPM character device |
| `crates/tapkvm-server/src/netd_gpio_sys.rs` | 121 | GPIO character-device ioctls |

A new file can join this list only if it is hardware or display I/O with no logic of its own. The logic stays outside and has tests. `android/src/jni_sys.rs`, `android/src/codec_sys.rs` and `android/src/sound_sys.rs` are built only for Android, so the report never measures them.

| Area | What is covered |
|---|---|
| `tapkvm-proto` | Frame header round-trip, error cases, JSON control shapes, codec strings |
| `annexb.rs`, `ogg.rs` | Access-unit splitting (byte-by-byte = whole buffer), Ogg page/packet parsing incl. spanning pages |
| `quality.rs` | Ladder caps (1080p30/720p60), **aspect ratio preserved for 16:10 / 5:4 / 4K**, no upscaling, even sizes. A viewer joins: the level drops at once. A viewer leaves: the level steps up. Sustained congestion, learned budget, blips ignored, pinned levels |
| `viewer_stream.rs`, `pipeline/second.rs`, `tests/second_stream.rs` | The second stream: who gets it, the way back with growing waits, the room of each encoder. Over real WebSockets: a new configuration, then a keyframe with DISCONTINUITY. A weak, a silent and a slow viewer, one through the tunnel, a recording and Home Assistant |
| `db/` | Users/devices/sessions, **user delete cascades devices and tokens**, TOTP columns, events. **Audit chain tamper detection**, audit pruning anchor. **flush, verify and reload, with a fall back to `.prev` on corruption**, data-dir lock |
| `auth.rs`, `totp.rs` | argon2id, tokens, rate limiting, RAM sessions, elevation. **Idle timeout (refresh on activity, device tokens exempt)**, pairing single-use. **RFC 6238 test vectors**, window, replay |
| `hub.rs` | GOP replay, keyframe resets the cache, **GOP cache bounded**, audio not cached, viewers/sampling, status de-duplication |
| `netd_admin/` | OpenSSH key parsing + SHA256 fingerprints, option prefixes. **authorized_keys edits keep every other line verbatim**. Path cleaning, passwd parsing, restore whitelist |
| `portal.rs` | Hotspot subnet, **redirect host parsing incl. IPv6 and injection refusal** |
| `control.rs` | Offline CLI commands, last-admin protection, audit entries |
| `edid.rs`, `v4l2.rs`, `pipeline.rs` | EDID checksums and refresh rates, timing parsing, pipelines for each platform |
| Recordings of the apps: `crates/tapkvm-proto/src/record_tests.rs`, `mkv.rs` | One file with picture and sound, with the times of the box. A break, a restart of the box, a picture of another size, random data. The sound track has no holes, and late sound keeps its time (D230). GStreamer reads the file of the writer (server tests) |
| Client `config.rs`, `tls.rs`, `ogg.rs` | Address normalisation **incl. bare IPv6** (`tapkvm_proto::normalize_address`, shared with the apps for phones), server store, fingerprint formats, Ogg CRC/pages |
| `tapkvm-proto` `h264.rs`, `yuv.rs`, `samples.rs` | What a stream says about its size and colours, and the colours on the screen. The samples are short streams of real encoders with known colours. **Each decoder of each app must show the same reference colours** (feature `test-support`) |
| Client `decode.rs`, `decode/` | The choice between hardware and software, and each fault of the hardware, with a stand-in in place of the graphics chip. **VideoToolbox of a Mac with stand-ins for its functions**: each picture, the references of each object, a missing function, errors, damaged streams. On a Mac, one more test uses the real functions |
| Engine of the apps for phones and tablets (D157, D158, D166, D231): `crates/tapkvm-mobile/src/engine_tests.rs`, `live_tests.rs`, `decoder_tests.rs`, `surface_tests.rs`, `pairing_tests.rs`, `scan_tests.rs`, `update_tests.rs`, `recording.rs` | Built for the PC as well, so `cargo test` runs it. The choice of the video decoder with simulated hardware that fails, stops or is late, and the pictures of real streams (D215). The app goes on while a simulated decoder hangs in a call, while it opens and while it closes. The saved boxes, their sealed tokens and names. The stream without a network (answers, what gets to the decoder after a lost packet, keyframe requests, the frame rate). **End to end against the stand-in box of the client**: sign-in, and the password only to the pinned certificate. Also a real H.264 picture decoded, and the reason from the box. Pairing: links read or refused with the reason, the code sent only to the certificate in the QR code. QR codes read from screens, turned camera frames and large photos. Updates: only a newer APK that the signed list names is used (D171) |
| Android screens (D166): `android/app/src/test/`, `android/app/src/androidTest/` | Kotlin. The JVM tests drive the screen logic with a fake engine (`scripts/build-android.sh --lint`, also in `check.sh`). They cover the order of Back, landscape while watching, sticky keys, the full-screen dock and updates. They also cover sound, snapshots, recordings, the fingers as the mouse (`TouchMouseTest`), the functions of the desktop client and the page of the permissions. The screen tests need an emulator or a phone (`--ui-tests`) |
| iOS app (D231): `ios/app/TapKVMTests/`, `ios/src/tests.rs` | Swift tests in the simulator, on one iPhone and one iPad (`scripts/build-ios.sh --test`). They cover the rules of the screens, the fingers, the encrypted tokens, sound, the video hardware, and the movie for Photos from a recording. The Rust tests of the C functions run on each computer |
| Robustness (`robustness_tests` modules) | Deterministic "poor man's fuzzing" on stable Rust, see §1a |

### 1a. Robustness tests and fuzzing

**Robustness tests** run with every `cargo test` (< 1 s in total). Each module has a tiny xorshift PRNG with a fixed seed, so failures reproduce exactly. Each module feeds in thousands of random and mutated valid inputs. It checks that nothing panics and that these invariants hold:

| Module | Inputs | Invariants |
|---|---|---|
| `tapkvm-proto` `robustness_tests` | Random/half-valid 16-byte headers. Every `Control` variant with random strings (escapes, NUL, emoji). Byte flips, truncations, splices of their JSON. 10 000-deep nesting | The `FrameHeader::decode` error matches the defect, decode → encode → decode round-trip. `Control` JSON round-trip. All mutated JSON that parses re-serialises to itself. Deep nesting is an error, not a stack overflow |
| `tapkvm-server` `annexb::robustness_tests` | Synthetic encoder streams (AUD/SPS/PPS/SEI, 1–3 slices, 3-/4-byte start codes), random bytes biased to `00`/`01`, mutations | One AU per picture. **Same output for any chunking** of the pipe. Every AU starts with a start code and contains a slice. `keyframe` ⇔ IDR slice present. ≤ 3 bytes buffered without a start code |
| `tapkvm-server` `ogg::robustness_tests` | Valid Ogg/Opus streams paginated with 1–255 lacing values per page (packets spanning pages), garbage prefixes, random bytes with `OggS`, mutations | Packets round-trip exactly. Same output for any chunking. No empty packets. ≤ 3 bytes buffered without a capture pattern |
| `tapkvm-client` `ogg::robustness_tests` | Random Opus packets around the 255-byte lacing boundaries | An independent strict reader validates every page CRC, sequence number, granule position and the packet bytes |
| `tapkvm-mobile` `sps::tests` | Sequence parameter sets (SPS) with each optional part at random, several changes in one, cuts, and bytes that look like start codes | No panic. The size is in the limits. The changed SPS describes the same pictures, and a second change does nothing |
| `tapkvm-server` `fuzz::tests` (D137) | The fuzz targets below, with valid seeds, every truncation of them, bit flips and random bytes (2 000–4 000 inputs each) | No panic. RTSP framing gives the same requests for any split. A refused backup writes nothing. No unsigned package opens. Adapter names are never empty. |

Known bugs that these tests find are kept as `#[ignore]`d tests named `known_bug_*` (run them with `cargo test -- --ignored`). Remove the `#[ignore]` with the fix. There are none now.

**Coverage-guided fuzzing** (`fuzz/`, cargo-fuzz + libFuzzer) needs a nightly toolchain. It is not part of the workspace (`exclude = ["fuzz"]`, own `fuzz/Cargo.lock`). The std-only parsers are compiled straight from their sources through `#[path]`. The other targets call `tapkvm_server::fuzz` (`crates/tapkvm-server/src/fuzz.rs`, built only with `--cfg fuzzing` or in tests). For this reason, the server is a library with a thin `main.rs` (D137).

| Target | Entry point | Asserts |
|---|---|---|
| `frame_header` | `FrameHeader::decode` | no panic, round-trip |
| `control_json` | `Control::from_json` (pre-auth WebSocket text) | no panic, round-trip |
| `annexb` | `AnnexBParser` (1st byte = pipe chunk size) | no panic, chunking-independent output, AU invariants |
| `h264_parameter_sets` | `h264::info`, `nals` and `low_delay` (what the viewers read from a stream), and `with_colours` (what the server writes) | no panic, the size and level stay, the colours are there after the change |
| `ogg` | `OggParser` (1st byte = pipe chunk size) | no panic, chunking-independent output |
| `rtsp_request_and_interleaved` | `rtsp::next_input` (requests and `$` packets, 1st byte = split size), then transport, Digest and nonce checks | no panic, same requests for any split |
| `backup_header` | `backup_crypt::read_header` and `decrypt` with a key that does not fit | no panic, nothing written when refused |
| `update_package_header` | `tapkvm_pkg::open` with a zero key | no panic, never opens |
| `ch9329_reply` | `kvm::adapter::probe_reply` for CH9329, the bridge and the gadget | no panic, no empty adapter name |
| `client_ogg` | the Ogg/Opus writer of the client, read back by the Ogg reader of the server | packets come back unchanged |
| `sps` | `sps::examine` of the Android app: the SPS of five encoders with changes (1st byte = which one), or any bytes | no panic, the changed SPS keeps the size and the colours |
| `api_json_bodies` | every admin API body type, setting validators, password and name rules | no panic |

**Findings (2026-12-13, 60 s per target):**
- In the 60-second runs, `client_ogg` showed that the Ogg reader of the server drops an audio packet that starts with `OpusHead`/`OpusTags`. The reader recognises headers by content, so it follows an encoder restart. The loss is one 20 ms frame at odds of 1 in 2⁴⁸ for real Opus. This is kept by design and excluded in the target.
- The other seven targets found nothing.

```bash
source scripts/rust-env.sh
rustup toolchain install nightly --profile minimal     # once, into ~/.cache/tapkvm/rust
cargo install --locked cargo-fuzz@0.13.2               # once
cd fuzz
cargo +nightly fuzz list
cargo +nightly fuzz run annexb -- -max_total_time=60   # or: make fuzz (60 s per target)
cargo +nightly fuzz run annexb artifacts/annexb/crash-…   # reproduce a finding
```
- cargo-fuzz keeps its corpora and findings in `corpus` and `artifacts` folders under `fuzz/`. `fuzz/.gitignore` keeps them out of git. Turn every finding into a robustness or regression test.
- CI runs each target for 30 s (`fuzz` job) on a dated nightly (`FUZZ_TOOLCHAIN` in `.github/workflows/ci.yml`). Every run uses the same compiler, so a failure there is a finding (D142).

**What has no unit tests (and how other tests cover it):**
- `netd` Wi-Fi/hotspot needs systemd and NetworkManager, so the tests for it run on a Pi (§4). In containers with systemd, `scripts/test-systemd-install.sh` tests the update and `scripts/test-restore.sh` the restore.
- netd admin operations run for real in the Docker e2e suite (§3).
- egui's test harness tests the window of the client without a screen (menus, toolbar, dialogs, clicks). Only the native window itself (`gui_sys.rs`) gets a manual check.

### 1b. Protection of the tests

`scripts/lib/check-tests.sh` is a stage of `scripts/check.sh`, also with `--quick`. It compares the files that you have now with the last release: the nearest tag `server-v*`, `client-v*` or `v*` before the current commit. The two commits of a release of both parts count as one. It takes a few seconds and compiles nothing. It fails in these cases:

| It prints | What is weaker |
|---|---|
| `removed` | A Rust test, a Kotlin test or a stage of `scripts/check.sh` is gone. A Rust file that no `mod` line names counts as gone |
| `ignored` | A test has a new `#[ignore]`, `#[cfg(...)]`, `@Ignore` or the like, also on its module or class |
| `fewer` | A shell test has fewer lines that check something (`fail`, `check`, `want` and the like) |
| `limit` | A limit is less strict: the coverage, the time of each fuzz target, the lengths of the writing rules, `-D warnings`. The table `LIMITS` in the script lists them. Also a lower `len() > N` in an assert of a test |

A test can move or get another name if its body stays the same. Spaces and comments do not count. If you change the body too, the check sees a test that is gone and a new one.

If a change is correct, add a line to `scripts/lib/test-exceptions.txt`. It has the text that the check prints, then `|` and the reason. A line without a reason fails. A line that is not needed fails too. For this reason, remove the lines after a release.

The check needs the tags and the history. Without them it says `NOT CHECKED`, and in CI it fails. It does not see all weaker tests. For example, it does not see an assert that is gone from a Rust test. A person must still review each changed test.

### 1c. Decoders with real graphics chips

`cargo test` uses stand-ins for the hardware. On a PC with a graphics chip, the same tests of the client also use each chip that the client finds:

```sh
cargo build -p tapkvm-client
export TAPKVM_TEST_GPU_CLIENT="$PWD/target/debug/tapkvm-client"    # or in $CARGO_TARGET_DIR
cargo test -p tapkvm-client --bin tapkvm-client each_decoder
# The long run: this many seconds for each half of each decoder. It needs a fast build.
export TAPKVM_TEST_SOAK_SECONDS=120 CARGO_PROFILE_TEST_OPT_LEVEL=2
cargo test -p tapkvm-client --bin tapkvm-client a_long_run -- --nocapture
cargo test -p tapkvm-mobile a_long_run -- --nocapture
```

- `each_decoder_…` checks the reference colours, 300 frames of an AMD encoder, and many changes of the size, with and without a restart of the stream.
- `a_long_run_with_many_changes` also changes the decoder, damages data and makes new connections. It prints the memory and the open handles of the client and of its process for the graphics driver. It fails if they grow.

The samples in `crates/tapkvm-proto/src/samples/` come from the encoders of a PC. The server makes them again, with its own command and its own parser, for each encoder that the computer has. The apps then decode each of them:

```sh
export TAPKVM_REAL_COLOURS=/tmp/colours TAPKVM_TEST_COLOURS=/tmp/colours
cargo test -p tapkvm-server --lib -- --ignored real_encoders_name
cargo test -p tapkvm-client --bin tapkvm-client each_decoder_shows_the_colours
cargo test -p tapkvm-mobile software_shows_the_colours
```

`TAPKVM_REAL_COLOURS` is the folder for the streams. The sources are RGB, YUY2 of a capture card, YUY2 with BT.709, JPEG, and an HDMI receiver of a board. If the text of the encoders changes, copy the new streams to the samples.

The apps before 1.6.1 give each picture to OpenH264 without a change. This shows that they play the stream of a VA-API encoder of this PC:

```sh
export TAPKVM_REAL_VA=/tmp/va TAPKVM_TEST_VA=/tmp/va
cargo test -p tapkvm-server --lib -- --ignored a_real_va_encoder
cargo test -p tapkvm-client --bin tapkvm-client an_app_of_1_5_1
```

## 2. Local end-to-end (no Docker)

```bash
export TAPKVM_CONFIG=/tmp/tapkvm/none.toml TAPKVM_DATA_DIR=/tmp/tapkvm/data TAPKVM_RUNTIME_DIR=/tmp/tapkvm-run
$CARGO_TARGET_DIR/debug/tapkvm-server init --credentials-file /tmp/tapkvm/creds.txt
$CARGO_TARGET_DIR/debug/tapkvm-server serve --backend test --https-port 8443 --http-port 8080 --no-netd \
    --dev-http-port 8081 --simulate-input-drop 90:8 --simulate-audio-toggle 45
```

- **Browser:** `https://localhost:8443`. `http://127.0.0.1:8081` is a loopback-only dev listener for browsers that refuse self-signed certificates.
- **Client:** `cargo run -p tapkvm-client` opens the window. Use *Add by address* `127.0.0.1:8443`, accept the certificate and sign in.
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

These flags exist only in builds with the `dev-tools` feature. `scripts/dev-server.sh` builds with this feature, and production builds refuse the flags.

Unix socket paths must be shorter than 108 bytes, so keep `TAPKVM_RUNTIME_DIR` short.

### This version with the last release (D190)

The server and the clients have separate releases, so a box and its clients can have different versions. `scripts/test-compat.sh` tests this server with the client of the last release, and the server of the last release with this client. In each direction the client signs in and receives video and sound for 10 seconds. Then it takes control, presses a key, moves the pointer and releases control. Two files stand in for the USB keyboard and mouse, and the test reads the key from them.

- The programs of the last release come from the source of its tag (`git fetch --tags`). They are built once, in `$TAPKVM_CACHE/compat/`.
- `scripts/check.sh` runs this test, on your computer and in CI.
- The apps for phones are not in this test. They use the same protocol code (`crates/tapkvm-proto`), and the tests of their engine use a stand-in box.

### One minute of normal use (D216)

`scripts/test-soak.sh` first examines the default uplink budget: a weak and a silent viewer must not change the picture of another one.

It starts a server with the test picture and uses it for about one minute, after a setup of the same length. In each round:

- the video encoder changes (one hardware and one software encoder, as far as the computer has them)
- two viewers join, and one of them can play only 720p. It gets the light stream, then says that it can play more, and goes to the main stream
- three viewers join and leave at once.

After each round, the script reads the memory, the open files, the threads and the child processes of the server. At the end they must be as after the first rounds. The limits are 12 MB, 3 files and 3 threads more, and one program each for the video and the sound.

- `scripts/test-soak.sh 3600` does this for one hour, and `--all` uses each encoder of the computer.
- `--keep` keeps the folder with the log of the server.
- `scripts/check.sh` runs it for one minute.
- `tests/e2e/viewer.py` is the viewer. It uses only the standard library of Python, so a new test can use it too. `tests/e2e/testbox.py` starts the server for it.

### The client with a server that changes its stream (D216)

`scripts/test-streams.sh` starts a server with colour bars in 1080p at 60. The connection, the router and the decoder thread of the desktop client run as in the app. The server moves this client four times between the main and the light stream, while another viewer stays on the main one. Each picture must show, also those that come at once at the start, in the right size and with the right colours.

- It uses OpenH264 and each graphics chip that the client finds. The names after the rate select the encoders: `scripts/test-streams.sh 60 x264enc openh264enc`.
- The encoder must have room for both streams. For this reason, the script is not part of `scripts/check.sh`.

## 3. Docker end-to-end suite (the main integration test)

```bash
docker compose -f docker/compose.test.yml down -v   # start from empty volumes
docker compose -f docker/compose.test.yml up --build --abort-on-container-exit --exit-code-from tester
```

`tests/e2e/split-updates.sh <tapkvm-server_…_amd64.deb of the last server release>` checks the updates from GitHub with a stand-in (D179). The published server, this server and their boxes each find the correct release. Then a joint release is "Latest" too, and the servers find the correct release again (D199). It uses the image of this suite, so run it after the suite.

`tests/e2e/moved-box.sh` gives a box another address and another hostname while an app watches it (D192, D193). The server and the app are real programs in two containers. The stream must go on, an app that starts later must find the box, and the audit trail must have both changes. `scripts/check.sh --e2e` runs it too.

The suite runs a real `tapkvm-server serve` (test pattern) and `tapkvm-server netd` (root), plus a tester container with `tests/e2e/e2e.sh`. Faults are injected all the time: HDMI loss every 30 s, audio toggle every 12 s, uplink capped at 10 Mbit/s.

**The checks** (the end of a run prints the count):
1. Public API, login, CSRF, viewer refused on the web. A weak password asks first, a too-short one stays refused.
2. Elevation by password. TOTP enrolment, sign-in, replay rejection. TOTP-off needs elevation.
3. Clients, pairing (single use), device tokens cannot use admin APIs, device revocation.
   - **3b:** Background polls do not keep a session alive. Changes made on the pages survive a save and a restart.
4. **Root helper for real:** Linux users, SSH key add/list/download/remove, keygen, file manager, backup contents, diagnostics, full log download.
   - File manager: mkdir/upload/no-overwrite/list/download/folder-as-tar/rename/protected paths/delete.
   - **Viewing** in the file manager: a range gives 206 with the right bytes, past the end 416. HTML is served as plain text. `..` and sealed files are refused.
   - **4b–4c:** recovery codes, sessions, scheduled backups, recording (and viewing a range of it), metrics, alerts. Home Assistant RTSP read by ffmpeg and the status card through a real Mosquitto.
   - **4e, accepted risks:** recording on a wearing disk asks (`409 risk_required`), starts after acceptance, is listed, and asks again after a reset. Also: a weak password, unencrypted alert and audit destinations, `risk.accepted` and `risk.reset` in the audit trail.
   - **4f–4g:** remote keyboard and mouse with its extra functions, the dashboard statistics and the sealed files (D71–D81). Each setting keeps its value after a save.
   - **4d, newer features:** cipher order (ChaCha20 negotiated when chosen). Built-in groups, and an operator who cannot promote themself or read the audit trail. Unencrypted video off by default, and its security check fails while it is on. AI crawlers refused. The settings command line (stage, revert, commit, limits). **A real shell through the web terminal** (command output, window size, used token refused). Kernel-module rules, the security checks with the facts from the root helper, shares. Recordings and scheduled backups into a share or USB drive that is not mounted are refused. A share in use is kept.
5. **Admin CLI** over the root-only socket: status, users, TOTP reset, pair, audit verify, flush. Offline edits are refused while the server runs.
6. **Three concurrent test clients (`tapkvm-test-client`) for 40 s:** quality steps down for 3 viewers on 10 Mbit/s.
   - Each client gets video and audio, sees HDMI loss *and* recovery, and sees audio unplug *and* replug. No client disconnects.
7. The audit chain verifies, and the key actions are present.
8. Form fields (item 16 GF9): the sign-in rules and session times at the edges of the limits that their routes send.
   - Each value is kept, the value one beyond the limit is refused, and the old value is put back.
   - The keep-awake and typing pause take any whole number in range, and `null` = the default. Values out of range are refused with the field named.
   - A sign-in name with spaces around it.

Exit code 0 means that all checks passed. CI runs the suite for each release tag and pull request (`.github/workflows/ci.yml`).

## 4. On the hardware (cannot be containerised)

First run the two scripts from the PC, after every deploy (and after a reboot):

```bash
scripts/pi-smoke.sh <user>@<host>              # health + a real 10 s stream session, ffprobe-checked
scripts/pi-smoke.sh <user>@<host> --no-stream  # health only, changes nothing
```

`pi-smoke.sh` checks these over SSH: the services, HDMI input, hardware-encoder errors in the kernel log, server warnings since start, power, temperature and memory. The stream test uses `tapkvm-test-client`. Build it with `cargo build -p tapkvm-client --features test-tools --bin tapkvm-test-client`, or name it with `TAPKVM_TEST_CLIENT_BIN`. The stream test signs in a temporary app device with a pairing code (the certificate fingerprint comes from the device over SSH). It records video and audio, decodes the video with `ffprobe`, and revokes the device again. The audit trail shows all three steps.

To test encoders on any machine (PC GPUs, the video engine of a board) with the exact pipeline of TapKVM:

```bash
scripts/encoder-test.sh                    # every encoder GStreamer has here
scripts/encoder-test.sh nvenc va x264      # only these
TAPKVM_BIN=/usr/local/bin/tapkvm-server scripts/encoder-test.sh   # on a device (needs ffprobe there)
```

### What was tested on real devices

This table is the only place for this information. Other documents do not repeat it. Add a row, or change it, after a test on a device.

| Part | Tested on | Everything else |
|---|---|---|
| The box | Raspberry Pi 3B with a C790 board. Up to 1.3.2 also a Raspberry Pi Zero W | Profiles with `status = "from-docs"` have their values from the documents of the vendor |
| Video encoders | A PC with NVIDIA and AMD graphics, and the encoder of the Raspberry Pi 3B | Each encoder is tested at the start on the device itself |
| Second stream | A PC with NVIDIA graphics: 1080p60, 1440p60 and 4K30 with the light stream, and four viewers | Simulated GStreamer programs, and the pipeline text of each board |
| Keyboard and mouse adapter | Raspberry Pi Pico (three wires, answers in both directions) and Arduino Micro, on a Raspberry Pi 3B with a C790. The Pico also on a DVR, with the relative mouse type. On that DVR, it got its firmware over the serial wires four times (D248) | Pico 2, Pico W and Pico 2 W: build, protocol and host tests |
| Video decoding in the apps | Linux PC with NVIDIA GeForce RTX 4070 SUPER and AMD Raphael graphics (Vulkan Video and VA-API), a Mac with an M1 (VideoToolbox), and OpenH264 | MediaCodec also ran on a tablet with a Spreadtrum chip and on phones. It runs in the Android emulator (13 and 15), on the surface and through memory, and with stand-ins. Vulkan Video on Windows ran in Wine. The Windows app has Direct3D 11, and no device ran it yet |
| Apps | Linux, Windows, macOS (Apple Silicon), Android phone and tablet | The tests of the apps also run on GitHub for each tag |
| App for iPhone and iPad | iPhone 17 and iPad mini in the simulator (iOS 26.2) | A build for devices, without a signature |

Then do these checks by hand, on each board type:

| Check | How | Expected |
|---|---|---|
| Power | `vcgencmd get_throttled` while streaming | `0x0` |
| Capture | Dashboard / `sudo tapkvm-server admin status` | input `locked`, 1920×1080 @ 30 (or 25 after the D3 fallback) |
| Pipeline | `sudo tapkvm-server pipeline` | `v4l2src … io-mode=dmabuf … v4l2h264enc` (Pi ≤ 4) |
| Unplug HDMI for 10 s, replug | viewers + log | "No HDMI signal" overlay, then recovery within ~2 s of replug |
| Change source resolution | log | `HDMI source mode changed`, picture continues |
| Audio | connect / disconnect I2S wires | "No audio" ↔ audio within about a minute after you connect the wires. When the HDMI picture returns, the box tries the sound again at once |
| 3–4 viewers on Wi-Fi | Dashboard → Stream | stays 1080p if it fits, otherwise steps down. Back up when viewers leave |
| Wi-Fi loss | switch the router off for 3 min | hotspot `TapKVM-Setup-…` after 2 min. Connects again when the router returns |
| Hotspot onboarding | join hotspot from a phone | captive page opens, network list, connect works. A wrong password shows an error after the hotspot returns |
| Power cut | pull power mid-stream, boot | DB loads (or falls back to `.prev`), audit chain verified |
| Latency | film a stopwatch on the source + viewer | typically 150–300 ms on a LAN |
| Share that TapKVM cannot write | an NFS export with the default `root_squash`, chosen for recordings | The start is refused at once: "not writable by the tapkvm user (uid …)", naming `all_squash,anonuid=…`. The Docker suite cannot test this: its server runs as root, which can write anywhere. `writable_for` and the folder tests of the root helper cover it |
| Hung share | recordings and backups on an NFS or SMB share. Then switch off the server of the share and open System → Storage & backup | The page answers within ~3 s with "folder not answering". The live preview and other pages continue to work. The Docker suite cannot test this (no share that hangs). The unit and API tests fake one with `fsprobe::hang` |
| Accepted risk on the device | start a recording into a folder on the SD card or eMMC | The page asks with the reason and an "I understand the risk" box. After acceptance, it records. Settings → Security → *Accepted risks* lists the folder, and *Reset* makes it ask again |

## Every supported distribution (D142)

The list is `scripts/lib/distro-images.txt` (a test checks it against `distros/*/os.toml` and `docs/PLATFORMS.md`). `scripts/test-distros.sh [image…]` runs these steps on each image. `scripts/check.sh --distros` and the `distros` matrix of CI also run it.

| Step | What it checks |
|---|---|
| unit | Every test binary (static musl builds, made once). The image is prepared by the checks and package step of the installer, plus iptables and util-linux. No network, but own network namespaces are permitted. Every binary runs, all failures are listed, and any skipped test fails the step. The binaries run from `$TAPKVM_CACHE/musl-tests`, which holds only them and the programs they start (`list.txt`, `bins.txt`). This folder is mounted away from where they were built, as in CI (built in one job, run in another). The part of the client is its window-less module tests (config, net, ogg, record, tls), built with `--no-default-features --features test-tools`. A test finds `tapkvm-server` beside itself (`crates/tapkvm-server/tests/common/program.rs`), not by its build path |
| packages | Our .deb (Debian, Ubuntu) or .rpm (Fedora, Rocky, Alma) is installed with its dependencies. The binaries report the release version, then the package is removed. On Arch, the update package is checked and unpacked as a device does it, plus the client tarball |
| upgrade | The previous release is installed, settings and data are written, the release is upgraded, and both are kept (.deb and .rpm). With `--prev`, also `packaging/test-client-upgrade.sh`. The 1.0.14 viewer package, set up as a Pi screen with a trusted stand-in box, becomes `tapkvm-client`. This happens through the package manager and through its own updater. It keeps its settings, trusted box and full screen at login. The upgraded 1.0.14 headless `tapkvm-client` package retires its TV box service and account (D144). From a release with a `tapkvm-client` package (1.0.15 and later), the step upgrades that client, set up as a Pi screen. It checks that the version goes up and that the settings, saved box and full screen at login are kept (D152). The previous release is the newest one lower than the version of the build (`scripts/lib/prev-release.sh`, the same in CI). If there is none, the upgrade is skipped |
| installer | `scripts/test-installer.sh`: OS detection and the package step (`TAPKVM_SETUP_STOP_AFTER_PACKAGES=1`). Unsupported systems are refused with their reason |
| systemd | `scripts/test-systemd-install.sh`: the whole installer with systemd as PID 1 (D156). Both services are active, and the admin page answers with its own certificate. If firewalld runs, the port is open. A second run and an update package keep both services active |

**Which packages:** `scripts/check.sh --distros` runs `scripts/test-distros.sh --pkgs build`. This builds the x86-64 server and client of this commit (`scripts/build-all.sh linux-x86_64`, used again if already built from this clean commit). It packages the .deb and .rpm in a temporary folder and tests those. The installer step and the Arch step use the same build (D146).

On Debian 13 and Fedora 44, the systemd step also runs `scripts/test-system-updates.sh` (D197). It does the system updates with the real package manager and a local repository. One run is killed in the middle of an installation, and the next run repairs it. That run also repairs two packages that need each other in the same version, when only one of them is new. The TapKVM package and a held package must stay.

If you run the script by hand without `--pkgs`, it takes the newest folder of each part. The folder must have the version of this source. For a part without such a folder, it takes `dist/prod/packages`. If you name the folder of one part (`--pkgs dist/release/<part>-<version>-snapshot.<commit>`), only that part is tested. The upgrade starts from the previous release of each part. The script finds these releases in `dist/release/`.

`scripts/check.sh --distros` also runs two tests that are not steps of this script:
- `scripts/test-arm-packages.sh` installs the ARM server and client packages under qemu: Debian 13 arm64 and armhf, Fedora 44 arm64, and Raspberry Pi OS as the installer sees it (D156). It also checks that the packages refuse ARMv6 (D194). The `arm-packages` job of CI does the same before each release.
- `scripts/test-client-update-unit.sh` checks the update service of the client packages in containers with systemd and without a network (D198). Debian 13 and Fedora 44 use their real package managers. A folder stands in for GitHub, with a key made for this run. Only a build with `--features test-tools` takes that key, and `scripts/package.sh` refuses such a build.
- `scripts/test-package-record.sh` checks the record of the package manager after an update package, with the real apt, dnf and rpm (D224). Debian 13, Fedora 44 and Rocky Linux 9 run without a network. A folder with a key made for this run stands in for the release.
- `scripts/test-tunnel-unit.sh` checks what cloudflared can reach under `deploy/tapkvm-tunnel.service` (D159).
- `scripts/test-restore.sh` restores a backup of the previous release on a new box, with systemd in two containers (D218). `scripts/release-check.sh` runs it.

**The Linux client on older systems (D153):** `scripts/test-client-floor.sh` (also `scripts/check.sh --distros` and the `client-floor` job of CI) runs on systems older than the supported list. The list is in `scripts/lib/client-floor-images.txt`: Amazon Linux 2, Ubuntu 18.04 and 20.04, Rocky Linux 8 (x86-64 and ARM64), Debian 10 (ARM64 and ARMv7). On each system, the main client package must be refused. Then `tapkvm-client-compat` (linked for glibc 2.17) installs, reports the version under both names, runs the full-screen launcher and is removed (`packaging/client/test-old-system.sh`). The glibc of the system must be older than 2.35.

ARM runs under qemu. `scripts/lib/qemu.sh` first checks the binfmt entries of the kernel (enabled, with the F flag so they work in containers) and names the fix. `scripts/bootstrap.sh` installs qemu (`qemu-user-binfmt`, `qemu-user-static`), and CI uses the `setup-qemu-action` of Docker. `scripts/package.sh verify-deb arm64` and the other foreign install tests check qemu in the same way.

**No test passes because it skips.** A test that runs a tool fails if the tool is missing, and tells what to install (`testtmp::need_tool`). Only missing hardware can cause a skip (`testtmp::skip_hardware`, recorded in `TAPKVM_TEST_SKIPS`), and then the full run of `scripts/check.sh` fails. The full run also runs ignored tests.

## Shell scripts

Each test runs in `scripts/check.sh` and on its own. The uninstaller test runs only with `--e2e`, because it needs Docker. The macOS check runs with `--e2e`, and in each other run but `--quick` when the build image is on the computer. Code scanning runs only with `--codeql`.

| Test | What it covers |
|---|---|
| `scripts/lib/check-attribution.sh` | No tool or assistant attribution in tracked files, commit messages, authors or tags (D139, also CI and the `commit-msg` hook) |
| `scripts/lib/test-install-env.sh` | Installer choices are kept between runs, the command line wins, and the file is read as data. SD-card protections apply only on flash (D134) |
| `scripts/build-firmware.sh --check` | The bridge firmware (D202): format, lint and build for the Pico, the Pico 2 and the Arduino Nano RP2040 Connect. The tests of its shared part run on this computer with a pretend USB bus. The starter program (D248) is tested with power cuts at each step, and with the real updater of the server. `cargo xtask uf2` checks each file |
| `firmware/arduino/test/run.sh` | The rules of the Arduino sketch, with a pretend board |
| `scripts/lib/test-captive.sh` | The name service of the setup hotspot (D252): the questions of phones and computers to a real dnsmasq |
| `scripts/lib/test-install-services.sh` | The installer keeps Wi-Fi off when an administrator chose that, and turns it on in the other cases. `smartd` does not start on a box without a disk to monitor, and a wrong configuration of it still shows as a failure (D200) |
| `scripts/lib/test-tunnel-scripts.sh` | The token and the unit of the tunnel in `--reset`, `uninstall.sh`, the scripts of the `.deb` and the scriptlets of the `.rpm`. Each script runs as a copy with its system paths in a temporary folder. Remote access that is on stays on after an update, and after a removal and a new install, also from 1.4.0. A token that is only left over turns nothing on. A reset and a purge leave no token |
| `scripts/lib/test-reset-record.sh` | `setup-pi.sh --reset` records the reset and keeps the audit trail in `/root` before the data goes. A failure of that does not stop the reset (D140). The person gets a warning, also when the program ends well and saves no file |
| `scripts/lib/test-update-apply.sh` | `update-apply.sh` with stand-ins for `systemctl` and `curl`. A good update (binary, restart, health on the configured address, links, pruning). A failed one, rolled back with the database copy. A rollback that also fails. A manual rollback. An IPv6 listener (D137). A damaged database copy, a swap that fails and a damaged release folder. The result never says success, and a version that works stays or comes back. Rollbacks and updates one after the other: each version gets the database as it was when TapKVM left it. **A kill before each step** of an update, a failed update and a rollback. A whole program and a whole database stay, and the next update works |
| `scripts/lib/test-dist.sh` | The dist/ layout (`scripts/lib/dist.sh`, D142) in a throwaway folder: platform names both ways, the paths, and a correct layout that passes. Each fault is named: the per-target folders and the packages folder of the old layout, stray files. A binaries folder with checksums but no binaries (or a listed binary missing). A package of another version (the old 1.0.0 dev packages). A release file outside its `SHA256SUMS`. A release folder without a signed list. No script, CI file or crate still uses an old path. Also which servers and clients `scripts/build-all.sh` builds for each name, with `TAPKVM_BUILD_PLAN_ONLY=1`. `linux-x86_64`: the server and client of the PC. `pi-3`: the ARM ones. A target name: that server only. Nothing: everything. Also that `check.sh --distros` tests the packages of this commit (D146). Also that no script, CI file, crate or `deny.toml` names an Intel or universal macOS target, set or disk image again (D147). `check.sh` also runs `dist_check` on the real `dist/` |
| `scripts/lib/test-docs.sh` | `scripts/lib/check-docs.sh` (run by `check.sh` on every tracked Markdown file) in a throwaway repository. Correct docs pass. The test catches and names each of these faults. A missing link target, a missing `#anchor`, a missing image, a missing script named in code or as a command, old dist/ paths. Also a `--flag` after a `scripts/<name>.sh` command that the script does not parse or that its `--help` does not list (or a script with no `--help`). Also a version in README or HANDOVER prose that is not the version of its part (server or clients). Also a remark about the state of tests ("untested") outside this file, the records and the released changelog sections. Placeholders (`<id>`, `*`, `YYYY-MM-DD`), web links, device paths and link-like text in code are left alone. `CHANGELOG.md` and `docs/devlog/` get only the link check. Files of vendored crates in `third_party/` are skipped (D142) |
| `scripts/lib/test-ste.sh` | `scripts/lib/check-ste.sh`, the check of the writing rules (D165), in a throwaway repository. Correct text passes, and each kind of fault is named |
| `scripts/lib/test-check-tests.sh` | `scripts/lib/check-tests.sh` (§1b) in a throwaway repository with a release tag. Correct changes pass, also a test that moved. Each way to make the tests weaker is named. The exceptions, no tests at all, and a clone without tags or history |
| `scripts/lib/test-version.sh` | `scripts/lib/version.sh` in a throwaway folder: each part has its own version. The desktop client, the Android app and the iOS app must have the same one (D190) |
| `scripts/lib/test-release.sh` | `release.sh` in a throwaway repository. The snapshot folder name for a clean and a changed tree. An untagged release build is refused, and a tagged one gets to the binaries (D142, a clean-tree snapshot once ended the script without a message). `scripts/macos-release-files.sh` names the Apple Silicon disk image as the release lists it, and nothing else. It stops at a set without its disk image, and refuses an Intel or universal set (D147). `joint` makes one release from the two parts at a stand-in for GitHub. It refuses each changed file, list, tag and commit (D199). `publish joint` refuses a draft when a part was made again after it. `tag` finds the release commit of each part. `test-distros.sh` tests both parts of a joint folder. `publish` leaves "Latest" on the newest joint release |
| `scripts/lib/test-release-tools.sh` | The steps of a release in a throwaway repository, with stand-ins for GitHub, the Mac, Docker and cargo. It goes through a server release, a client release and a full release, from the checks to `publish`. Each job of `ci.yml` is a step of `release-check.sh` or in its list of jobs that a PC cannot do. The disk image of a Mac is used only if GitHub made none. A draft with a wrong file, wrong notes or no provenance is refused. If GitHub does not answer a question, the step fails. False secrets are in each place where a real one is. The test fails if one gets into the output, a log file or the arguments of a program |
| `scripts/lib/test-uninstall.sh [image]` | `uninstall.sh` in a clean container: nothing installed, a normal uninstall (data and user kept, other files untouched), `--purge`. The token of the tunnel is kept and named, and `--purge` deletes it. Refusal for a `.deb` install and for non-root. A system without `systemctl` (D137) |
| `packaging/client/test-kiosk.sh` | The full-screen launcher of the client (`tapkvm-client-kiosk`). Also the start after an update and the way back from a version that does not run (D198) |
| `packaging/client/test-kiosk-unit.sh` | The same launcher in a temporary service of the user, with the real systemd and a stand-in client. The screen stays on after an update, also with an older launcher. Quit ends it. Without a user session of systemd, the test is skipped (D198) |
| `scripts/lib/test-qemu.sh` | `scripts/lib/qemu.sh` with fake binfmt entries: platform names to qemu names, and the own processor of this machine needs nothing. An entry enabled with F passes. A missing, disabled or F-less entry is refused with the fix named. Bootstrap installs qemu, the foreign-container scripts check it, and CI sets it up (D153) |
| `scripts/lib/test-attribution.sh` | Which commit messages and file names `check-attribution.sh` refuses, and which ordinary words it lets pass (D139, D140) |
| `scripts/lib/test-watchdog.sh` | The hardware-watchdog step of the installer with a mocked `systemctl`. A value that systemd already uses is left alone. A watchdog that is off gets a 60 s drop-in and asks for a reboot. A second run changes nothing. PCs and boards without `/dev/watchdog0` are skipped. `daemon-reexec` never runs (D142) |
| `scripts/lib/test-shells.sh` | Oh My Zsh and its two plugins, against local git repositories in place of upstream. The first run installs the newest commits. The next run takes new upstream commits and keeps the plugins. If there is nothing new, it says "up to date". An upstream that cannot be reached leaves the installed one with a warning. The report names the commits (D88) |
| `scripts/lib/test-brew.sh` | Which Homebrew release is taken, against a local git repository. The highest x.y.z tag in version order (4.10.1 over 4.9.0). Pre-releases and other tags are ignored. A new release is seen on the next look. A repository that cannot be reached fails with no answer (D86) |
| `scripts/lib/check-macos.sh` | The server, the client and the release tool compile for macOS (`cargo check --target aarch64-apple-darwin` in the build image, zig compiling the C and C++ parts). Nothing is linked, because linking needs the SDK of Apple. Any warning fails it, as does any warning in the Windows compile check of check.sh (D143). `scripts/check.sh` runs it when the build image is on the computer, and `scripts/check.sh --e2e` always runs it. The cross job of CI runs it too. The server of 1.0.15 did not compile for macOS, and nothing on Linux found the problem |
| `scripts/lib/codeql-local.sh` | CodeQL for Rust, JavaScript and the workflows, as CI runs it (D164). A result fails unless `.codeql-accepted` lists it with its reason. `scripts/fetch-codeql.sh` installs the tool once |
| `scripts/lib/check-windows.sh` | The client and the release tool compile for Windows, and the tests of the client build (D156). With `--ubuntu`, it uses the tools of the computers of GitHub in a container. `release-check.sh` does that. The server is never built for Windows (D143) |
| `scripts/lib/test-ci.sh` | The GitHub workflows, read only. Every workflow parses. The test job runs `scripts/check.sh` (from 1.0.14 to 1.0.15 it only installed tools and passed). The client release waits for every job that builds or tests. The server release waits for all of them but the client jobs, which do not run on a server tag (D190). Every job has a time limit and every action is pinned to a full commit. No job builds or publishes a development build (D181). Every `.gitleaksignore` entry names a commit, file and rule of this repository, under a comment with the reason. Every job starts with the SHA-256 checkout, none with `actions/checkout`. Every job that runs `scripts/check.sh` installs shellcheck 0.11.0, checked by its sha256, not the 0.9.0 of the runner. It also fetches the whole history and the tags (a shallow clone fails the `.gitleaksignore` check with that reason). macOS: `macos-arm64` (Apple Silicon, D147) builds on macOS 27. Its fallback `macos-arm64-fallback` runs the same steps on macOS 26, only when the first build did not succeed (D168). These are the only macOS jobs. Only the repository variable `MACOS_BUILT_LOCALLY` can skip them. The job `macos` that the release waits for passes only if one build succeeded or the variable is 1. The test evaluates its condition for each pair of outcomes. Its script runs with each outcome, also `abandoned` (GitHub gave the build no runner), which must fail and say so (D151). The test evaluates the condition of the release job, which must be false if a job that it needs ended abandoned. A Linux job runs `scripts/lib/check-macos.sh`. The macOS build makes no server. The Windows builds and the cross build make no `tapkvm-server.exe` (D143: the server is released for Linux only). Needs the YAML module of Python (`scripts/bootstrap.sh` installs it) |
| `scripts/lib/test-load.sh` | `scripts/lib/load.sh` on fake machines (2 to 64 threads, little and much memory, cgroup limits, the tools of macOS). The plan, the start gate, `--jobs` and `--max-load`. Real jobs side by side, with a failure named and peaks recorded. A job that hangs ends at its limit with all its processes: a child, one whose parent has ended, and one that ignores `SIGTERM`. The same for `check.sh` itself, with a stage that hangs, a Ctrl-C and a closed terminal. Each stage has a limit |

`scripts/lib/pkg-cache.sh` (sourced by `test-distros.sh` and `test-installer.sh`) keeps downloaded distribution packages in one Docker volume for each package family and release. Thus the distribution tests do not download them again. Package lists are downloaded again on every run. `TAPKVM_PKG_CACHE=0` turns the cache off.
