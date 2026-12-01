# Testing TapKVM

## 1. Unit and in-process integration tests (no hardware, no network, no root)

```bash
source scripts/rust-env.sh
cargo test --workspace                    # 94 tests, ~10 s
cargo test -p tapkvm-server tests::          # just the integration suites below
scripts/check.sh                          # the same, plus fmt, clippy, scripts, CSS
```

**In-process integration suites** (`crates/tapkvm-server/src/tests/`). They build a full `App` with an in-memory DB and netd off (`tests/mod.rs`):

| Suite | Drives | Covers |
|---|---|---|
| `tests::api` (15) | The real axum router via `tower::oneshot` + `MockConnectInfo` | Public vs admin endpoints, login errors and **rate limiting**, **CSRF**, viewers refused on the web, **elevation** gate and drop, root-level endpoints (elevation, then 503 without netd), **TOTP** enrol/login/replay/disable/CLI reset, last-admin and self protection, disable/reset revokes tokens, clients and **single-use pairing**, device revocation, logout, settings validation and supervisor notification, audit verify/CSV, log download order, stream-token scope, 404s and embedded GUI |
| `tests::stream` (9) | Real TCP listener + tokio-tungstenite | Handshake; **GOP replay** from the last keyframe; live audio; invalid token; web cookie refused; **pre-auth stats tolerated** (regression); other pre-auth messages refused; stream tokens single-use; ping/pong and pushed status; admin kick; server-full; **slow viewer skips to the next keyframe** |
| `tests::supervisor` (4) | `input::run` with a scripted **fake `gst-launch-1.0`** (stream / silent / die modes) | Lock + codec string from the SPS; **stall → unstable → lost → failure recorded → recovery → failures reset**; crashed pipeline restarted with its error recorded; **3 viewers join → quality level 1 → pipeline restarted at 4 Mbit/s**; admin pin → 720p; simulated signal loss is *not* counted as a failure |

| Area | What is covered |
|---|---|
| `tapkvm-proto` | Frame header round-trip, error cases, JSON control shapes, codec strings |
| `annexb.rs`, `ogg.rs` | Access-unit splitting (byte-by-byte = whole buffer), Ogg page/packet parsing incl. spanning pages |
| `quality.rs` | Ladder caps (1080p30/720p60), **aspect ratio preserved for 16:10 / 5:4 / 4K**, no upscaling, even sizes, join → immediate drop, leave → step up, sustained congestion, learned budget, blips ignored, pinned levels |
| `db.rs` | Users/devices/sessions, **user delete cascades devices and tokens**, TOTP columns, events, **audit chain tamper detection**, audit pruning anchor, **flush → verify → reload → corruption fallback to `.prev`**, data-dir lock |
| `auth.rs`, `totp.rs` | argon2id, tokens, rate limiting, RAM sessions, elevation, **idle timeout (refresh on activity; device tokens exempt)**, pairing single-use; **RFC 6238 test vectors**, window, replay |
| `hub.rs` | GOP replay, keyframe resets the cache, **GOP cache bounded**, audio not cached, viewers/sampling, status de-duplication |
| `netd_admin.rs` | OpenSSH key parsing + SHA256 fingerprints, option prefixes, **authorized_keys edits keep every other line verbatim**, path cleaning, passwd parsing, restore whitelist |
| `portal.rs` | Hotspot subnet, **redirect host parsing incl. IPv6 and injection refusal** |
| `control.rs` | Offline CLI commands, last-admin protection, audit entries |
| `edid.rs`, `v4l2.rs`, `pipeline.rs` | EDID checksums and refresh rates, timing parsing, pipelines per platform |
| Client `config.rs`, `tls.rs`, `ogg.rs` | Address normalisation **incl. bare IPv6**, server store, fingerprint formats, Ogg CRC/pages |

**What isn't unit-tested (and how it's covered instead):**
- `netd` Wi-Fi/hotspot and update/restore need systemd and NetworkManager, so they're tested on a Pi (§4);
- netd admin operations run for real in the Docker e2e suite (§3);
- the desktop GUI window is checked by hand.

## 2. Local end-to-end (no Docker)

```bash
export TAPKVM_CONFIG=/tmp/tapkvm/none.toml TAPKVM_DATA_DIR=/tmp/tapkvm/data TAPKVM_RUNTIME_DIR=/tmp/tapkvm-run
target/debug/tapkvm-server init --credentials-file /tmp/tapkvm/creds.txt
target/debug/tapkvm-server serve --backend test --https-port 8443 --http-port 8080 --no-netd \
    --dev-http-port 8081 --simulate-input-drop 90:8 --simulate-audio-toggle 45
```

- **Browser:** `https://localhost:8443`. `http://127.0.0.1:8081` is a loopback-only dev listener for browsers that refuse self-signed certificates.
- **Client:**
  ```bash
  TAPKVM_CLIENT_CONFIG=/tmp/tapkvm/client.toml target/debug/tapkvm-client add 127.0.0.1:8443 --trust --user …
  ```
  then `target/debug/tapkvm-client record --duration 10 --summary-json`.

**Fault injection** (`serve --help`):

| Flag | Simulates |
|---|---|
| `--simulate-input-drop PERIOD:DUR` | HDMI signal loss |
| `--simulate-stall PERIOD:DUR` | Frames stop while the pipeline stays up |
| `--simulate-audio-toggle SECS` | I2S wires unplugged/replugged |
| `--simulate-uplink-kbps N` | Weak Wi-Fi uplink |

Unix socket paths must be shorter than 108 bytes, so keep `TAPKVM_RUNTIME_DIR` short.

## 3. Docker end-to-end suite (the main integration test)

```bash
docker compose -f docker/compose.test.yml up --build --abort-on-container-exit --exit-code-from tester
```

It runs a real `tapkvm-server serve` (test pattern) and `tapkvm-server netd` (root), plus a tester container with `tests/e2e/e2e.sh`. Faults are injected throughout: HDMI loss every 30 s, audio toggle every 12 s, uplink capped at 10 Mbit/s.

**About 80 checks:**
1. public API, login, CSRF, viewer refused on the web;
2. elevation by password; TOTP enrolment, sign-in, replay rejection; TOTP-off needs elevation;
3. clients, pairing (single use), device tokens can't use admin APIs, device revocation;
4. **root helper for real:** Linux users, SSH key add/list/download/remove, keygen, file manager (mkdir/upload/no-overwrite/list/download/folder-as-tar/rename/protected paths/delete), backup contents, diagnostics, full log download;
5. **admin CLI** over the root-only socket: status, users, TOTP reset, pair, audit verify, flush; offline edits refused while the server runs;
6. **three concurrent native clients for 40 s:** quality steps down for 3 viewers on 10 Mbit/s; each receives video and audio, sees HDMI loss *and* recovery, sees audio unplug *and* replug, and never disconnects;
7. the audit chain verifies, and the key actions are present.

Exit code 0 means everything passed. CI runs it on every push (`.github/workflows/ci.yml`).

## 4. On the hardware (can't be containerised)

Run after `setup-pi.sh` on each board type:

| Check | How | Expected |
|---|---|---|
| Power | `vcgencmd get_throttled` while streaming | `0x0` |
| Capture | Dashboard / `sudo tapkvm-server admin status` | input `locked`, 1920×1080 @ 30 (or 25 after the D3 fallback) |
| Pipeline | `tapkvm-server pipeline` | `v4l2src … io-mode=dmabuf … v4l2h264enc` (Pi ≤ 4) |
| Unplug HDMI for 10 s, replug | viewers + log | "No HDMI signal" overlay, then recovery within ~2 s of replug |
| Change source resolution | log | `HDMI source mode changed`, picture continues |
| Audio | connect / disconnect I2S wires | "No audio" ↔ audio within ~5 s |
| 3–4 viewers on Wi-Fi | Dashboard → quality | stays 1080p if it fits, otherwise steps down; back up when viewers leave |
| Wi-Fi loss | switch the router off for 3 min | hotspot `TapKVM-Setup-…` after 2 min; reconnects when the router returns |
| Hotspot onboarding | join hotspot from a phone | captive page opens, network list, connect works; a wrong password shows an error after the hotspot returns |
| Power cut | pull power mid-stream, boot | DB loads (or falls back to `.prev`), audit chain verified |
| Latency | film a stopwatch on the source + viewer | typically 150–300 ms on a LAN |
