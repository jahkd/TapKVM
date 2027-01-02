# TapKVM protocol — for client and app authors

This is everything a new client (iOS, Android, another desktop app) needs.
The reference implementations are:
- `crates/tapkvm-client/src/net.rs` (Rust)
- `portal/src/lib/stream.ts` (browser, WebCodecs)
- `crates/tapkvm-mobile` (the engine of the apps for Android, iPhone and iPad)

The wire types live in `crates/tapkvm-proto`.

**Protocol version: 1** (`tapkvm_proto::PROTOCOL_VERSION`). Any breaking change bumps it.

---

## 1. Transport and trust

- Everything uses **HTTPS / WSS on one port**, 443 by default (`server.https_port`).
- The server certificate is **self-signed**. Clients do **not** validate it against CAs. They **pin its SHA-256 fingerprint** instead (DECISIONS.md D4):
  1. **First contact:** connect and accept any certificate. Read `GET /api/info`.
     Compute the SHA-256 of the DER certificate that the server presented. Show it to the user as `AB:CD:…`.
     - The user compares it with the dashboard, with `/root/tapkvm-admin-credentials.txt`, or with the `fp=` value in a pairing QR code.
     - Store it after the user confirms.
  2. **Every later connection:** reject any certificate whose fingerprint differs.
  3. Still verify the TLS handshake signature, so the pinned certificate cannot be replayed without its private key.
- **Discovery:** mDNS/DNS-SD service `_tapkvm._tcp.local.`, with TXT records:
  - `v`: protocol version
  - `fp`: certificate fingerprint (a hint: still confirm it with the user)
  - `name`: display name

  An app can also use `fp` to find a saved box at a new address (D192). The record is only a claim: any device can send it. Send the token there only after the pinned certificate answered.

  mDNS only works on the local network, so **always offer manual `host[:port]` entry** for VPN or routed setups (D26).

## 2. Accounts and sign-in

Apps are for **viewer** accounts (admins may use them too). The web GUI is admin-only (D27).

### `POST /api/login`
```json
{ "username": "living-room-tv", "password": "…", "totp": "123456",
  "device": { "name": "Jane's iPhone", "platform": "ios" } }
```
- `platform` is one of `linux`, `macos`, `windows`, `ios`, `android`, `web`, `other`.
- `totp` is only needed when the account has two-factor enabled.
- Response `200`:
```json
{ "token": "<43-char bearer token>", "user": "living-room-tv", "role": "viewer",
  "device_id": 7, "expires": 1830000000 }
```
- Errors are JSON `{"error": "…", "code": "…"}`:
  - `401` with `code: "totp_required"`: ask for the 6-digit code and retry with `totp`.
  - `403` with `code: "totp_enrol_required"` (apps, and `POST /api/pair`, D137): the device needs an authenticator for this account (`auth.require_totp`) and it has none. No token is issued. Tell the person to set one up in the admin page.
  - `401` with `code: "totp_invalid"`: wrong or already-used code.
  - `401` without a code: wrong username or password. On `/api/pair`: invalid or expired pairing code.
  - `403` without a code: a sign-in without `device`, for an account that can only watch or through the tunnel.
  - `429`: too many failed attempts (wait 10 minutes). After 5 wrong authenticator codes: `code: "totp_throttled"`.
  - `503` with `code: "device_key_locked"` or `"totp_unreadable"`: the box cannot check authenticator codes. Ask for a recovery code and send it as `totp`.
  - `503` without a code: the box is busy with other sign-ins. Try again in a moment.

### `POST /api/pair`
Pairing codes come from the admin ("Add client", or `tapkvm-server admin pair <user>`). They have 6 digits, are valid for 10 minutes, and can be used once.
```json
{ "code": "123456", "device": { "name": "Living room TV", "platform": "android" } }
```
The response is the same as for `/api/login`. The admin GUI also shows a QR code containing:
```
tapkvm://pair?host=<host[:port]>&code=<6 digits>&fp=<sha256 hex>[&tunnel=<hostname>]
```
An app that scans it can pin `fp` straight away, with no fingerprint confirmation step. The admin page also shows the link as text, with *Copy*: the desktop client takes it in *Add by address*.

While remote access is on, the box adds `tunnel=<hostname>` (D176). When `host` does not answer, the app sends `GET /api/info` and `POST /api/pair` through the tunnel (see *Through the tunnel* below), with `fp` pinned in the box's own TLS. A tunnel that is not a plain hostname is not used. An app adds a box by its internet name only with a pairing code: the first certificate must never come through Cloudflare.

### Token use
- REST calls send `Authorization: Bearer <token>`.
- The stream WebSocket sends the token in its first message (below), never in the URL.
- Tokens last the *App sign-ins* setting (Settings → Security → Sign-in sessions, `session.app_token_days`, 1–365 days). Its default is `server.device_token_days` from the config file (90). A change applies to new sign-ins (G25).
- A token stops working when the admin revokes the device, disables or deletes the user, or the user's password is reset with sign-out.
- Store the token in the platform keychain (iOS Keychain, Android Keystore).

## 3. The stream: `wss://<host>/api/stream`

A full-screen display that nobody operates connects to `/api/stream?display=1` (D197). A restart after system updates does not wait for it. It gives no rights, and if this connection takes control, the restart waits.

### Handshake
```
server → {"type":"hello","protocol":1,"server_name":"tapkvm-pi","server_version":""}
client → {"type":"auth","token":"<token>"}               (within 10 s; send nothing else first —
                                                          ping/pong/client_stats before auth are ignored)
server → {"type":"auth_ok","user":"…","role":"viewer","device_id":7}
server → {"type":"config", …}   {"type":"status", …}
server → binary frames (starting with the current keyframe group)
```
A client that only shows the box on a full-screen display adds `?display=1` to the address (D198). A restart of the box after system updates (D197) does not wait for such a client. A box that does not know the parameter ignores it.

If auth fails, the server sends `{"type":"auth_error","reason":"…"}` and closes the connection. Do not retry with the same token. Ask the user to sign in again.

### Text messages (JSON, tagged by `type`)

| type | direction | fields | meaning |
|---|---|---|---|
| `hello` | S→C | `protocol, server_name, server_version` | First message. `server_version` is empty: the server tells no version before sign-in |
| `auth` | C→S | `token` | First client message. Do not send `client_stats` etc. until `auth_ok` (the server skips them, but they are wasted) |
| `auth_ok` / `auth_error` | S→C | `user, role, device_id` / `reason` | |
| `addresses` | S→C | `addresses`: a list of `ip:port`, 8 at most | Each private address where the box serves the apps now (D192). Sent after `status` (and `kvm_state`), before `tune_options`, and when an address changes. Only to app sign-ins, not to the browser preview. Not on the unencrypted link: ignore it there. Keep the list, and try it with the pinned certificate when the saved address does not answer |
| `config` | S→C | `video: VideoConfig?, audio: AudioConfig?` | Sent after auth and whenever parameters change (quality switch, source change) |
| `status` | S→C | `input, audio, viewers, level, auto_quality, hint?` | Sent whenever anything changes. `hint` is optional and was added without a version bump (ignore it if unknown). It is a plain-language diagnosis while there is no picture: no signal, unsupported source mode, or probable HDCP protection. Show it with the "no signal" overlay |
| `ping` / `pong` | both | `t` (opaque u64) | Answer every `ping` with a `pong` echoing `t`. The server pings right after `auth_ok` and then every 5 s, and drops clients silent for 30 s. |
| `client_stats` | C→S | `fps, dropped, buffer_ms` | Optional, about once a second. Shown to the admin |
| `decoder_info` | C→S | `decoder, hardware, width, height, fps` | Optional (D216). The largest picture that the viewer can play without a delay, and its frames each second. A smaller picture can have more frames, in proportion to the pixels. TapKVM's desktop client sends `vulkan`, `videotoolbox` (Mac) or `openh264` as `decoder`. Send it after `auth_ok`, and again when the decoder or one of the values changes. The values can go down while the computer is busy, and up again later. Without it, the server sends at most 1080p30 or 720p60. A larger picture waits until the message arrives, then it starts at its last keyframe. A viewer that cannot play it gets the light stream if the server has one. Without it, one such viewer lowers the level for all. The server limits the sizes to 8192 and `fps` to 240. It keeps 32 characters of the name. Older servers ignore it |
| `client_info` | C→S | `app, system, playing, hardware, keep?` | Optional (D259). Texts for a person. `app` is the app and its version, and `system` is the system and the model. `playing` says what decodes now and why. `hardware` says what the video hardware can do. Send it only if the person at the device allowed it. Send it after the first picture, and again when a text changes. If all four are empty or missing, the server forgets them and deletes what it kept. Send that once in each encrypted connection while the person does not allow it. `keep: true` (D263) lets the server keep the connection: 10 for each device, 30 days at most. Send it only if the person was told so. It keeps 300 characters of each. Without `keep`, it forgets them when the viewer disconnects. Older servers ignore it |
| `stream_report` | C→S | `seconds, kbps, received, shown, dropped, errors, decode_ms, width, height, longest_gap_ms, sound_gaps, sound_buffer_ms` | Optional (D262). The last ten seconds of the stream, as numbers. The consent is that of `client_info`, and the server ignores a report before it. Send the first one after six seconds, then one each ten seconds, and never on the unencrypted link. The server ignores a first report before 4 s, and a later one less than 8 s after the one before. It refuses values that cannot be. 0 means "not known" |
| `request_keyframe` | C→S | — | Optional. Keyframes come every second anyway |
| `kicked` | S→C | `reason` | Admin disconnect, revoked device, access removed, or server full (`"server full"`: retry later). On the unencrypted link, see *Reconnection* |
| `kvm_take` / `kvm_release` | C→S | — | Remote keyboard/mouse (D44), only with `kvm.control`: take (or take over) / give back control. Answered by `kvm_state`. Refused on the unencrypted link: connect over TLS first |
| `kvm_pointer` | C→S | `x, y` (0.0–1.0 of the picture from top-left), `buttons` (bit 0 left, 1 right, 2 middle, 3 back, 4 forward), `wheel` (steps, + = up, optional) | Pointer state. Ignored unless this connection controls |
| `kvm_key` | C→S | `code` (DOM `KeyboardEvent.code`, e.g. `KeyA`, `Enter`, `ShiftLeft`), `down` | Key press/release |
| `kvm_keys_up` / `kvm_rehome` | C→S | — | Release every key and button (focus lost) / relative mouse: park the pointer in the corner again |
| `kvm_move` | C→S | `{dx, dy, buttons, wheel}` | Direct movement in pixels of the picture that this viewer gets (the last `config`), like a real mouse (pointer lock). Relative mode: passed on in ±127 steps (scale applied). Absolute: moves the position |
| `kvm_text` | C→S | `text` (≤ 4096 characters) | Type this on the source (D73): the server makes key presses in the layout the source is set to (`kvm.layout`). Controller only |
| `kvm_macro` | C→S | `name` | Play a saved macro (D73). Controller only. Audited as `kvm.macro_run` |
| `kvm_typed` | S→C | `typed`, `skipped?` (characters with no key in that layout), `error?` | Answer to `kvm_text` / `kvm_macro` |
| `power` | C→S | `action`: `wake` or `press` | Power control (D75). Needs `power.control`. Forced off and reset are admin-page only |
| `power_result` | S→C | `ok`, `message` | Answer to `power` |
| `tune` | C→S | `mouse_mode`: `absolute`/`relative` and/or `quality`: `auto` or a level (`0` = best) | Change the box for everyone, from a viewer (D125). Mouse type: only the connection holding remote control. Quality: needs `settings.manage`. Refused on the unencrypted link. Audited (`kvm.change`, `settings.change`) |
| `tune_result` | S→C | `ok`, `message` | Answer to `tune` |
| `tune_options` | S→C | `quality`, `mouse` (may this connection change them), `quality_auto`, `level`, `levels[]` (`width`, `height`, `fps`, `bitrate_kbps`), `mouse_mode` | Sent after sign-in (not on the unencrypted link), after every `tune`, and when remote control changes hands |
| `restart_notice` | S→C | `seconds?, reason, can_postpone` | The device restarts in `seconds` after system updates (D197). Sent on connect during the countdown, and on each change. Without `seconds`: the restart does not come now. Also on the unencrypted link |
| `postpone_restart` | C→S | — | Postpone that restart by one hour. Needs `kvm.control` or `system.manage`, read again for each request. Refused on the unencrypted link. After a refusal, this connection gets `restart_notice` again |
| `kvm_state` | S→C | `available, note?, controller?, you, mode` (`absolute`/`relative`), `macros?` (names of saved keyboard macros, run with `kvm_macro`, G17) | Only to TLS connections with `kvm.control`: after `status` on connect and whenever control or availability changes. When the permission is given or removed, the connection gets one `kvm_state` and one `tune_options` within 5 s. After a removal, `available` and `you` are false and `note` gives the reason. Ignore if unknown |

**VideoConfig:**
```json
{ "codec": "avc1.640028", "width": 1920, "height": 1080, "fps": 30, "bitrate_kbps": 6000, "level": 0 }
```
`codec` is a WebCodecs/RFC 6381 string. `level` is the quality-ladder index (0 = best).

**AudioConfig:**
```json
{ "codec": "opus", "sample_rate": 48000, "channels": 2 }
```

**status.input:**

| Value | Meaning | What to show |
|---|---|---|
| `locked` | Frames are flowing | Video |
| `unstable` | Short gap | **Keep showing the last frame** with a "Buffering…" indicator |
| `lost` | No HDMI signal or recovering | Last frame + "No signal: waiting for the source" |
| `starting` | Pipeline (re)starting | Last frame or a spinner |

**status.audio:**

| Value | Meaning |
|---|---|
| `active` | Opus packets are flowing |
| `paused` | Pause playback. Resume when `active` again |
| `unavailable` | Show "No audio" (e.g. the I2S wires are not connected) |
| `disabled` | Turned off by the admin |

### Binary messages (media)
Each WebSocket binary message carries **one** media unit: a 16-byte header followed by the payload.

```
offset size field
 0     2    magic "XV" (0x58 0x56)
 2     1    protocol version (1)
 3     1    kind: 1 = video, 2 = audio
 4     1    flags: bit0 KEYFRAME, bit1 HAS_CONFIG (SPS/PPS inside), bit2 DISCONTINUITY
 5     1    reserved (0)
 6     2    generation, u16 big-endian: increments on every encoder restart
 8     8    pts, u64 big-endian, microseconds on the server's monotonic clock (shared by audio and video)
16     …    payload
```

**Video payload:** one H.264 **access unit** in **Annex-B** format, including start codes.
- Keyframes carry SPS and PPS (`HAS_CONFIG`).
- There are no B-frames.
- Keyframes arrive about every second.
- Profiles: High, or Constrained Baseline with software encoders.
- Decoder notes per platform:
  - **iOS (VideoToolbox):** convert Annex-B to AVCC (length-prefixed). Build the `CMVideoFormatDescription` from the SPS/PPS in each keyframe.
  - **Android (MediaCodec):** feed the Annex-B access units directly. Set `csd-0`/`csd-1` from SPS/PPS, or let the codec read them in-band.
  - **OpenH264:** some encoders (AMD VA-API) send High with `pic_order_cnt_type` 0. OpenH264 then keeps pictures back and loses them. `tapkvm_proto::h264::low_delay` changes the SPS to prevent this. A server from 1.6.1 on asks such an encoder for Constrained Baseline, which needs no change.
  - **Decoders that keep pictures back:** without `max_num_reorder_frames` in the SPS, a decoder can wait for some frames. `low_delay` adds the value 0. TapKVM never sends B-frames.
  - **WebCodecs:** configure `VideoDecoder` with `codec` and no `description`, which means Annex-B. Give `codedWidth` and `codedHeight` too.
- A player that leaves a frame out must wait for the next keyframe. Each frame needs the one before it.

**Rules:**
- Start decoding at a frame with `KEYFRAME`.
- On `DISCONTINUITY`, or when `generation` changes, **reset the decoder and wait for the next keyframe**. Resolution may have changed. A `config` message is sent too, before that keyframe.
- The server can move a viewer to a second, lighter stream and back (`video.second_stream`). The viewer gets a `config`, then a keyframe with `DISCONTINUITY`. The two streams never mix. An app needs nothing new for this.
- If decoding falls behind, drop frames until the next keyframe rather than adding latency.

**Audio payload:**
- One raw **Opus** packet: 48 kHz, stereo, usually 20 ms.
- There is no Ogg/RTP framing. Packets go directly into the platform Opus decoder.
- Audio is only sent while the video input is `locked`.

### Reconnection
- On any network error, reconnect with backoff (1, 2, 4 … 10 s).
- Keep the last frame on screen and show "Reconnecting…".
- Reset the backoff when a connection lasts 30 s.
- Do **not** reconnect after `auth_error` or `kicked` (except "server full").
- **On the unencrypted link (D62)**, anyone on the network can forge these two messages. Do not believe them there: connect again over TLS. The server remembers an admin disconnect on that link for 10 s. It repeats `kicked` once on the next TLS stream of the same sign-in.
- Answer the server's `ping` with `pong`: a connection silent for 20 s counts as gone. When the same device connects again, the server closes its silent connections and gives their place to the new one (D132). Thus a dead connection never blocks the reconnect of its device after a network drop.

## 4. REST API reference

**Auth column:**

| Value | Needs |
|---|---|
| public | nothing |
| any | any signed-in user |
| admin | a web session of the admin page (cookie, and `X-CSRF-Token` on each request that is not `GET`) with the permission of the route ([ACCESS.md](ACCESS.md)). A bearer token of an app is refused (403) |
| **elev** | admin plus an elevated web session (D30): `POST /api/elevate` first, otherwise `403 {"code":"elevation_required"}` |

All bodies are JSON unless stated otherwise.

**Background requests.** A web-session request with the header `X-TapKVM-Background: 1` gets
the usual checks. It is not activity: it does not restart the idle sign-out (D33). The admin
page sends it on the polls it makes on its own (`/api/status`, `/api/system/stats`, `/api/viewers`,
`/api/connected`, `/api/jobs` while a job runs), so an open, unattended tab still signs out.

**Accepted risks (D142).** Some actions can do harm, but an admin may still want them. Such an
action changes nothing and answers:

```
409 {"code": "risk_required", "risk": "<code>", "reason": "…", "error": "…"}
```

Send the same request again with `"risk_ack": "<code>"` in the body (for a raw
upload: `?risk_ack=<code>`), and the action goes ahead. The acceptance is audited as `risk.accepted`.

The answer can be another question. Then send all accepted codes, with commas between them:
`"risk_ack": "reboot.in_use,reboot.unsaved"`. The codes are:

- `recording.wear`: a recording folder on an SD card, eMMC or unknown system disk (kept per folder)
- `recording.ram_cap`: more than 100 MB of recordings in memory (kept)
- `reboot.unsaved`: reboot or restart when the save before it failed (asked every time)
- `reboot.updates`: reboot while the system updates run (asked every time, D197)
- `reboot.in_use`: restart after system updates while someone controls, records or watches (asked every time, D197)
- `update.downgrade`: an older package (asked every time)
- `password.weak`: a common password, one with the user name or a straight run (asked every time).
  The length limits stay a 400.
- `video.board_limit`: video beyond the limits of the board profile (kept)
- `forward.cleartext`: alerts, remote syslog or audit forwarding to an unencrypted destination
  (asked when the destination changes to one).

Kept acceptances are the setting `risk.<code>[.<target>]`. `GET /api/risk` lists them and
`POST /api/risk/reset` forgets them.

**Missing hardware (D142).** TapKVM probes what the machine can do. It does not take this from the
board profile. `GET /api/capabilities` answers `{usb, capture, encoder, audio, hotspot}`, each
`{present, reason}` (what was found, or why it is missing). The file-system probes run again on
every request, on kernel device events and every minute. The encoder (GStreamer) is probed once
after start-up.

An action that needs a missing feature answers `400 {"code": "missing_hardware", "feature": "<key>", "reason": "…",
"error": "Not available on this hardware: …"}` and changes nothing. Today this is only one action:
turning the USB keyboard/mouse gadget on without a USB device controller.

| Method & path | Auth | Purpose |
|---|---|---|
| `GET /api/info` | public | `{name, protocol, fingerprint, tunnel}`: no software version before sign-in (admins: `/api/status`). `tunnel`: the Cloudflare tunnel's hostname while remote access is on, else `null` (D159) |
| `POST /api/login`, `POST /api/pair` | public | See §2. The web GUI also sends `client_time_ms` (its clock) for the clock/skew fix (D40). Without `device`, `/api/login` starts an **admin web session** (cookie `tapkvm_session`, returns `csrf`) |
| `POST /api/logout` | any | End the session or token |
| `GET /api/session` | any | `{user, role, csrf, device_id, totp_enabled, elevated_secs, elevated_minutes, recovery_codes_left, password_rules: {min, max}}` (`password_rules`: the web-account password length the dialogs show and limit) |
| `GET /api/sessions` | admin | `{web: [{id, user_id, username, ip, agent, created, idle_secs, elevated, current}], apps: [{id, user_id, username, device, platform, last_seen, last_ip, created, expires}], me}`. `me` is the caller's user id (the page offers *Sign out* on the caller's own rows, and on others' with `devices.manage` or `users.manage`) |
| `POST /api/sessions/revoke {id}` | admin / **elev** | Sign out one session. The session of another user with `users.manage` needs elevation (`users.manage`). For other users, `devices.manage` is enough. A signed-out app is disconnected at once |
| `POST /api/sessions/revoke-others` | admin (web) | Sign out all of your other web sessions → `{revoked}` |
| `POST /api/elevate` | admin (web) | `{code}` (TOTP **or a recovery code**) or `{password}` (no TOTP) → `{elevated_secs, totp_enrol_required}`. Lasts `session.elevated_minutes` (20 by default), and each elevated change starts that time again. A wrong password is `401 wrong_password`, a wrong code `401 totp_invalid`. The code says that the session itself is still valid |
| `POST /api/elevate/drop` | any | End elevation early |
| `POST /api/session/stream-token` | admin | 60-second single-use token for the browser preview's WebSocket |
| `POST /api/me/password` | any | `{old, new, risk_ack?, sign_out_apps?}` → `{ok, ended_sessions, apps_signed_out}`. A wrong `old` is `401 wrong_password` (the session stays valid). A weak new password asks `password.weak` (409). The other admin-page sessions and the open pairing codes of the account end. `sign_out_apps: true` also signs out the account's apps (D175) |
| `POST /api/me/totp/setup` → `/enable {code}` | **elev** | Start and confirm TOTP enrolment (setup returns `secret`, `uri`, `qr_svg`, enable returns 10 one-time `recovery_codes`, shown once). A wrong code is `401 totp_invalid`, too many are 429 |
| `POST /api/me/totp/recovery-codes` | **elev** | Replace the recovery codes (old ones stop working) |
| `POST /api/me/totp/disable {code}` | **elev** | Turn TOTP off (also needs a valid code) |
| `GET /api/status` | any admin page sign-in | Without `dashboard.view`, only `{server: {name}, me, notices, restart_notice}`. `restart_notice`: the restart that comes after system updates (D197), `{type, seconds, reason, can_postpone}` as on the stream, or null. Dashboard: stream, input (incl. `hint`, `slow`: why more than 1080p30 is off, or null, `light`: the running light stream `[width, height, fps, kbit/s]` or null, `light_fps`, `second_ready`, `second_note`: why it cannot start), audio, quality ladder (`held`: why a level 0 above 1080p30 is not in use. `"viewer"`: a viewer cannot play it, `"wait"`: a viewer ended it a short time ago, `"rest"`: nobody needs it, or null. `held_s`: the seconds until it can come back, at least), system, Wi-Fi, storage, `disk_kind` (the system disk: `"SD card"`, `"eMMC"`, `"SSD"`, `"hard disk"`, or null when unknown), `clock {now, synced, implausible, warning}`, `backup {schedule, dir, keep, last, last_scheduled, last_download, last_error, reminder}` (`last`: any backup, `last_scheduled`: the last scheduled one, which the schedule counts from), `recording`, `server.custom_tls`, `metrics_token` |
| `GET /api/system/stats` | dashboard.view | Dashboard statistics (D78): `{info: {model, board, os, kernel, arch, cpu_model, cores, hostname, version}, uptime_s, interval_s, history_max, samples: [{t, cpu, cores[], load[3], mem_used_mb, mem_total_mb, swap_used_mb, swap_total_mb, temp_c, net: [{iface, rx, tx}] (bytes/s), disks: [{name, total, free}], tapkvm_rss_mb, viewers}]}`. Sampled every 5 s only while this is being requested |
| `GET /api/health` | dashboard.view | System health (D103), from the last run of the `health` job: `{checked, worst: ok\|unknown\|warn\|fail, items:[{id, title, status, detail}], raw, job}`. **Check now** runs the job (`POST /api/jobs/health/run`). Also `hardware` (live, as below). The hourly check adds items `tpm` and `rtc` when there is something to say. |
| `GET /api/hardware-trust` | dashboard.view | D135: `{key: {mode: software\|tpm\|mismatch, tpm: {name, version_major, device}?, marker: {manufacturer, version_major, fingerprint, device, bound_at}?, problem?, note?}, rtc: {state: none\|unbound\|ok\|problem, rtc?: {device, name, since_epoch, hctosys}, drift_secs?, reason?}, crypto: {arch, aes, sha, pmull}, system: {systemd, network_manager, gnu_tar, mac, restorecon}, system_problems: [text]}` (D136: what the running system provides. The root helper refuses jobs whose tool is missing). `mismatch` = a TPM this device was bound to is gone, different, cleared or refuses: the secrets stay locked. `/api/status` carries `hardware: {key_problem, rtc_problem}` for banners. |
| `GET /api/viewers`, `POST /api/viewers/{id}/kick` | `users.view` / `devices.manage` | Live connections. `decoder {name, hardware, width, height, fps}`: what it said in `decoder_info`, or null. `stream`: `main` or `light`. `stream_reason`: `decoder`, `silent` (it did not say what it can play), `slow` or null. `display`: a full-screen display (`?display=1`, D197). `details`: it sent `client_info`. A kick is refused (403) for a viewer of an account with more permissions than the caller. The audit entry names the account, device and address (D175) |
| `POST /api/viewers/{id}/details` | `users.view` **elev** | The device of a viewer (D259): `{user, device_name, app, system, playing, hardware, stream: {findings: [{level, text}], snapshots: […], refused}}`. `snapshots` has the stream reports that passed the checks, the newest first (D262). 404 if the viewer is gone or told nothing. Each answer is audited as `viewer.details` |
| `GET/POST /api/users`, `POST/DELETE /api/users/{id}` | `users.view` / `users.manage` | Users (D49). `GET` adds `groups`, `direct_perms`, effective `perms`. `POST /api/users/{id}` also takes `groups` (ids) and `perms` (keys): replaces them. Elevated when the change touches admin-page access or someone who has it. Refused if it would leave nobody with `users.manage`. A weak `password` on create or change asks `password.weak` (409, `risk_ack`), checked before anything changes. `{reset_password: true}` answers `{ok, password, ended_sessions}` (admin-page sessions signed out). With `sign_out_apps: true` the account's apps are signed out too (`apps_signed_out: true`, D175). `note`: at most 200 characters, audited as `user.note`. Without `users.manage` the answer is 403 before the id is looked up |
| `GET /api/connected` | `dashboard.view` | `{usb:[{port,vendor_id,product_id,manufacturer,product,speed,class}], usb_host_link:[{controller,state,speed,words}], hdmi:{source,device,backend,lost_since,hint}, network:[{ip,mac,interface}], viewers}`. `mac` only with `network.manage` (D54) |
| `GET /api/compliance/lynis`, `POST /api/compliance/lynis` | `compliance.view` / `compliance.fix`, **elev** | Lynis results (D99). `GET` → `{installed, running, report:{meta, tests_executed, findings:[{kind: warning\|suggestion, id, text, details, solution}]}, raw, accepted:{ID:{note, by, at}}}`. `POST {id, accept, note}` accepts a finding as a known risk (note 5–300 chars) or withdraws that. Audited. |
| `GET /api/lynis?report=<id>` | `compliance.view` | The Lynis page (D101): `{installed, official: version\|null, running, selected, history:[{id, hardening, version, warnings, suggestions}], report, raw, compare:{new, resolved}\|null, accepted, jobs:{lynis_update, lynis_scan}}`. `id` = scan time (unix seconds). `GET /api/compliance/lynis` returns the same. `report.handled`: findings TapKVM's own setup already answers, each with `why` (they are not in `findings` and not counted. Today: DEB-0880 "copy jail.conf to jail.local" while `/etc/fail2ban/jail.d/tapkvm.local` exists) |
| `DELETE /api/lynis/reports/{id}` | `compliance.fix`, **elev** | Delete a kept Lynis report (audited `lynis.report_delete`). |
| `GET /api/system/hardware` | `dashboard.view` | The hardware inventory (D122): `{system, memory_mb, cpu_clock:{now_mhz, min_mhz, max_mhz, governor}, firmware:{vendor, board, firmware, boot, serial}, interfaces:[{name, kind, state, mac, speed_mbps, mtu, driver, bus, addresses}], bluetooth:[{name, address, bus}], disks:[{name, kind, model, size_bytes, removable, connection, serial, mounts}], pci:[{slot, class, vendor_id, device_id, vendor, device, driver}], pci_named, usb, sensors:[{chip, label, kind, value, unit}], capture:[{name, label, driver}], sound:[{index, id, driver, name}], power:[{name, kind, status, percent, online}], memory_modules:[{slot, size_mb, kind, speed_mhz, maker, part, serial}], ids_shown}`. `memory_modules` and a PC's serial number come from the root helper (SMBIOS). Empty without it. `mac`, Bluetooth `address` and every `serial` are null unless the caller has `network.manage` or `system.manage`. |
| `GET /api/system/hardware/download` | `dashboard.view` | The same list as a JSON file (`<name>-hardware.json`). Audited as `hardware.download` with whether identifiers were in it. |
| `GET /api/system/encoders` | `dashboard.view` | The H.264 encoders and their tests (1.6.1): `{encoders:[{kind, element, name, device, hardware, state: works\|failed\|untested, reason, selected}], missing:[{name, reason}], notes:[text], testing, speed:{p1080, p1440, p2160, at}\|null, limit:{auto, on_request, reason}}`. `missing`: a GPU or video chip without an encoder, and what it lacks. `speed`: frames a second, only on a PC. A size that is not known is `null`. `auto` and `on_request`: `{p720, p1080, p1200, p1440, p2160}`, the highest frame rate for each size (0 = the size is not possible). |
| `POST /api/system/encoders/test` | `settings.manage` | Test all encoders again, and on a PC measure the speed again. It answers at once with the list and `testing: true`. A second test at the same time is refused (409). The video starts again only if another encoder is selected. Audited as `hardware.encoder_test`. |
| `GET /api/tools` | `dashboard.view` | fail2ban, needrestart, apt-listbugs, libpam-tmpdir (D119): `{pm, mem_mb, tools:{<name>:{supported, installed, package, hardening, active?, managed?, mode?}}, needrestart_last, applied}`. Installing = `POST /api/compliance/fix` with the tool's hardening id. |
| `POST /api/tools/remove` | `security.manage` (fail2ban, libpam-tmpdir) or `system.manage`, **elev** | `{tool}`: remove the package and TapKVM's file for it. Also drops its hardening id so the daily job does not reinstall it (audited `tools.remove`). |
| `GET /api/fail2ban` | `compliance.view` | `{installed, active, managed, jails:[{name, failed_now, failed_total, banned_now, banned_total, banned:[ip]}], limits:{maxretry, findtime_min, bantime_min, ignoreip}, your_ip}`. |
| `POST /api/fail2ban/unban` | `security.manage`, **elev** | `{jail, ip}` (audited `fail2ban.unban`). |
| `POST /api/fail2ban/settings` | `security.manage`, **elev** | `{maxretry 2–20, findtime_min 1–1440, bantime_min 1–10080, ignoreip:[IP or CIDR, ≤ 20]}`. Rewrites the jail file and reloads fail2ban (audited `fail2ban.settings`). |
| `GET /api/needrestart` | `dashboard.view` | A needrestart check (up to 2 min): `{installed, kernel:{running, expected, status, reboot}, microcode_reboot, services:[{name, protected}], sessions, mode, checked}`. One scan runs at a time. Callers at the same moment share it. Within 60 s of the last scan, the kept result answers, unless a restart or mode change came since. |
| `POST /api/needrestart/restart` | `system.manage`, **elev** | `{service}`: restart one listed service. TapKVM and the network stack are refused (audited `needrestart.restart`). |
| `POST /api/needrestart/mode` | `system.manage`, **elev** | `{mode: "l"\|"a"}`: list only, or restart automatically after upgrades (audited `needrestart.mode`). |
| `GET /api/listbugs` | `settings.view` | The last apt-listbugs check: `{last:{at, packages, bugs:[{package, severity, id, title}]}\|null, running, outcome}`. |
| `POST /api/listbugs` | `system.manage`, **elev** | Start a check of the pending updates against Debian's bug tracker (audited `listbugs.check`). |
| `GET /api/jobs` | `settings.view` | Scheduled jobs (D100): `{jobs:[{id, title, what, choices, schedule, link, last, ok, result, ms, next, running, can_run, reboot, set_perm, run_perm, history:[{t, ok, result, ms, by}]}], clock_trusted}`. `set_perm`: what changing the schedule needs (`security.manage` for a security setting, else `settings.manage`, null without a schedule). `run_perm`: what Run now needs besides `settings.view`. `reboot`: the job restarts the device (the page asks first). For those jobs, `next` is the next 03:00 to 05:00 local window that the scheduler will use. The row `security_updates` shows the automatic updates of the system itself (D197): `schedule` is `on`, `off`, `not available` or `unknown`, and `security` has `{available, on, program, scope, origins, last_run, last_ok, last_result, next_run}`. |
| `POST /api/jobs/{id}` | the job's `set_perm` (`security.manage` + elevation for a security setting, `system.manage` + elevation for `system_updates`) | `{every}`: change an owned job's schedule (audited `job.schedule`). |
| `GET /api/jobs/system_updates` | `settings.view` | The monthly system updates (D197): `{job, day, from, to, when, next, clock_trusted, refused, helper, restart}`. `job`: the row of `GET /api/jobs`. `refused`: why the last start did not happen (`{at, code, text}`). `helper`: `{pm, unsupported, running, still_running, run}`. `run` has `status`, `step`, `message`, `notes`, `restart` and `changes:[{name, old, new}]` (no `old`: new package, no `new`: removed). `restart`: `{mode, countdown, pending, checked}`. `pending`: `{run, reason, since, automatic, attempts, missed, after, postpones_left, blocked, requested}` or null |
| `POST /api/jobs/system_updates` | `system.manage`, **elev** | `{every?, day?, from?, to?, restart?}`: only the given fields change (audited `job.schedule`). `every`: `off` or `monthly`. `day`: `first-sunday` to `last-saturday`, or `1` to `31` (the last day in a shorter month). `from` and `to`: `HH:MM`, local time, 30 minutes apart at least. `restart`: `ask`, `needed` or `never`. Answer as `GET` |
| `POST /api/jobs/system_updates/run` | `system.manage`, **elev** | Start now, also outside the window: `{started:true, task, id}`. A refusal is 400 with the reason. It does not count as a run |
| `GET /api/jobs/system_updates/log?id=` | `settings.view` | `{id, lines, truncated, runs}`: the log of a run (without `id`: the last one) and the runs that have a log. Passwords are hidden |
| `POST /api/jobs/system_updates/restart {risk_ack?}` | `system.manage`, **elev** | Restart the device for the updates. 409 `reboot.in_use` if someone controls, records or watches, and the questions of `POST /api/system/reboot` |
| `POST /api/jobs/system_updates/postpone {until}` | `kvm.control`, or `system.manage` with **elev** | Postpone the restart. `hour`: one hour, three times in a window at most. `window`: the next window. Answer `{after}`. Audited `system.restart_postponed` |
| `POST /api/jobs/{id}/run` | `settings.view` + the job's own permission | Run a job now, in the background (audited `job.run`). `{started:true, task}`: `task` is its bell item (D161). A restart job (`reboot_daily`, `reboot_weekly`) is first noted and saved to the system disk like `POST /api/system/reboot`. A failed save answers 409 `risk_required` (`reboot.unsaved`) unless the optional body `{risk_ack:"reboot.unsaved"}` accepts it. |
| `GET /api/automations` | `settings.view` | Automations (D100): `{automations:[{id, title, what, on, state, switch, set_perm, link}]}`. `set_perm` as for jobs (null without a switch). |
| `POST /api/automations/{id}` | the switch's `set_perm` | `{on}`: switch an automation that has a switch (audited `automation.set`). |
| `GET /api/storage/locations` | `settings.view` or `recording.manage` | Where recordings and backups can go (D97). `wears`: the path is on a system disk that is an SD card, eMMC or unknown, so recording there asks first. A folder must be inside one of these paths. Answer: `{locations:[{id, kind: internal\|ram\|share\|usb\|media, label, path, available, free_bytes, wears}]}` |
| `GET /api/usb`, `POST /api/usb`, `DELETE /api/usb/{id}` | `settings.view` / `system.manage`, **elev** | USB drives (D97). `GET` → `{volumes:[{dev, uuid, fs, label, model, size_bytes, added, mounted_at, free_bytes}]}`. `POST {uuid}` mounts that filesystem for TapKVM (now and at every plug-in). `DELETE` unmounts and forgets it → `{removed, label, uuid}`. It is refused while recordings or backups go there, or while a recording is running there. If the drive does not unmount (busy), it is kept. Audited, also a refusal |
| `GET /api/shares`, `POST /api/shares`, `DELETE /api/shares/{name}` | `settings.view` / `system.manage`, **elev** | Network shares (D55). `GET` answers `{shares, max}` and adds `mount_point` and `status:{mounted,free_bytes,total_bytes}`. `DELETE` is refused while recordings or scheduled backups go there, or while a recording is running there. If the share does not unmount (busy), it is kept, unit and password file included. Audited, also a refusal. The `password` is for SMB only, and `null` keeps the saved one. Body: `POST {share:{name,kind:nfs\|smb,server,path,username,domain,version,read_only}, password}` |
| `GET /api/compliance` | `compliance.view` | `{summary:{pass,warn,fail,unknown}, checks:[{id,title,criteria,status,detail,advice,fix,link}], note}` (D53) |
| `POST /api/compliance/fix` | `compliance.fix`, **elev** | `{id}` from `compliance::FIXES`. Slow ones (packages, scans, `needrestart_restart`) answer `{started:true}` and run in the background. `hotspot_password_new` is refused while the hotspot runs. Audited |
| `POST /api/linux-users/sudo` | `ssh.manage`, **elev** | `{name, nopasswd}`: passwordless sudo on/off (one drop-in per account, `zz-tapkvm-<user>`, D111), validated with `visudo`, then confirmed by asking sudo as that user. Reply `{name, nopasswd, checked: "sudo"\|"rules"}`. Audited |
| `GET /api/stream/plain`, `POST /api/stream/plain` | `settings.view` / `security.manage`, **elev** | `{enabled, port}` (D62): unencrypted video for apps on the local network. `GET` adds `running`. Audited |
| `GET /api/system/modules`, `POST /api/system/modules` | `settings.view` / `system.manage`, **elev** | `{loaded:[{name,size,used_by,protected}], boot:[names]}`. `POST {name, load, persist}` loads/unloads through the helper and edits the boot list (`/etc/modules-load.d/tapkvm-admin.conf`). Modules TapKVM needs cannot be unloaded. Audited (`system.module`) (D67) |
| `GET /api/system/packages` | `settings.view` | `{pm, updates:[{name,version}], checked, running, upgrade_cmd, install_cmd, terminal}`: available updates (read-only, no list refresh). Installing and upgrading run in the web terminal (D67) |
| `GET /api/terminal`, `POST /api/terminal` | `settings.view` / `security.manage`, **elev** | `{enabled, user, users, accounts, policy}` (D66, D120): web terminal on/off and the Linux accounts it may run as (`users`, `user` is the first, the default). `accounts`: what can be chosen. POST `{enabled, users:[…]}` (or the older `{enabled, user}`), at most 8. The terminal WebSocket's first message may name the account: `{token, resize, user}`. One that is not on is refused. Audited (`terminal.settings`). `GET` also returns `policy: {allowed, users}`, root's decision in the config file (D113). Turning it on outside that policy is refused |
| `GET /api/audit/forward`, `POST /api/audit/forward` | `settings.view` / `security.manage`, **elev** | `{target, tls_fingerprint}` (D114): copy every audit entry to `udp://`, `tcp://` or `tls://host:port` (RFC 5424) or an `https://` webhook (JSON batches). Empty target = off. Changing it to `udp://` or `tcp://` asks `forward.cleartext` (409, `risk_ack`). `GET` adds `status: {sent, dropped, queued, queue_size, last_sent, last_error}`. Audited (`audit.forward`: of a webhook only the host is recorded) |
| `GET /api/access-review[?format=csv]` | `audit.view` + `users.view`, **elev** | Access Review (D115): users (role, groups, effective permissions, authenticator, disabled), groups, admin-page sessions, app sign-ins with expiry, camera logins, Linux accounts with sudo rights. JSON, or CSV with one row per account or sign-in. Each export audited (`access.review`) |
| `POST /api/terminal/token` | `terminal.use`, **elev** | `{token}`: single-use, 60 s, tied to this admin-page session. 400 while the terminal is off (D66) or the policy of root does not allow it (D113) |
| `GET /api/terminal/ws` | token in the first message | WebSocket. Browser → server: first `{"token", "resize":[cols,rows]}`, then binary keystrokes and `{"resize":[cols,rows]}`. Server → browser: binary terminal output, `{"closed":"reason"}` at the end. Audited (`terminal.open`, `terminal.close`) |
| `POST /api/stream/plain-token` | `stream.view`, app (device) sign-in, local address | `{token, port}`: single-use 60 s token for `ws://<device>:<port>/api/stream` (view-only). 404 while off (D62) |
| `GET /api/tls/ciphers`, `POST /api/tls/ciphers` | `settings.view` / `security.manage`, **elev** | `{order: auto\|chacha\|aes}` (D59): which cipher the HTTPS server prefers. Every choice is encrypted. `GET` adds `active`, `aes_hardware`, `choices`. Applies to new connections at once. Audited |
| `GET /api/sign-in-rules`, `POST /api/sign-in-rules` | `settings.view` / `security.manage`, **elev** | `POST {require_totp?: bool, password_min_length?: 8–64}` (D135). With `require_totp`, accounts with a permission that needs elevation can still sign in and elevate by password. But that elevation only unlocks the setup of their own authenticator. Other serious actions answer `403 {code: "totp_enrol_required"}`, and turning the authenticator off is refused. Passwords: length floor everywhere. A common or board-default password, or one with the user name, asks `password.weak`. The root CLI refuses it. Audited as `auth.rules` |
| `GET /api/session-times`, `POST /api/session-times` | `settings.view` / `security.manage`, **elev** | `POST {max_hours 1–24, idle_minutes 5–120, elevated_minutes 5–60, app_token_days 1–365}` (D56, D115, app sign-ins 90 days by default, and lowering it shortens sign-ins already issued). `GET` returns `{settings, defaults, limits}`. Audited |
| `GET /api/storage`, `POST /api/storage` | `settings.view` / `settings.manage` (moving the system log: `system.manage`, **elev**) | System-disk write intervals (D52): `{flush_minutes 5–60, security_flush_seconds 10–120, journal_on_sd, journal_sync_minutes 5–60, journal_max_mb 16–256}`. `GET` adds `limits`, `defaults`, `db_bytes`, `estimate`, `auto`, `recommended` and `manual` (the values set by hand, kept while `auto` is on) |
| `GET /api/perms` | `users.view` | `{perms: [{key, category, label, elevation}], groups: [{id, name, description, builtin, perms, members}]}` |
| `POST /api/groups`, `POST /api/groups/{id}`, `DELETE /api/groups/{id}` | `users.manage`, **elev** | Custom groups `{name, description, perms}`. Built-ins (id < 100) are fixed. A group with members cannot be deleted |
| `POST /api/login/code` | public | `{code}` from `sudo tapkvm-server admin login-code` (D50, D188) → elevated web session like `/api/login`. One use, 10 minutes |
| `POST /api/users/{id}/pairing` | `devices.manage` | New pairing code + QR. For someone else who can use the admin page: `users.manage`, elevated (impersonation) |
| `POST /api/clients {name, note?, pairing?}` | admin | Viewer account + generated password (+ pairing code) |
| `GET /api/devices`, `POST /api/devices/{id}/revoke\|rename`, `DELETE /api/devices/{id}` | admin | Devices. `reports` is the number of kept connections |
| `POST /api/devices/{id}/reports` | `users.view` **elev** | The last connections of a device (D263): `{user, device_name, keep_connections, keep_days, connections: [{started, ended, reports, about, hardware, findings, total, snapshots, refused}]}`, the newest first, times in ms. `about` has the texts of `client_info`. 404 if there is no such device. Each answer is audited as `device.reports` |
| `GET /api/events?level&q&limit&before`, `GET /api/events/live` (SSE), `GET /api/events/download` | admin | Operational log (all levels, D32). Each row is `{id, ts, level, source, message}`, newest first. For the next page send `before=<ts>:<id>` of the last row (rows sharing that timestamp are not skipped). A plain `before=<ts>` means everything older than it |
| `GET /api/audit?q&limit&before`, `GET /api/audit/verify`, `GET /api/audit/download` | admin | Hash-chained audit trail (D33). In the CSV download, a field that starts with `=`, `+`, `-`, `@`, a tab or CR gets a leading `'`. Thus a spreadsheet does not run it as a formula. That `'` is not part of the hashed value |
| `GET/POST /api/settings` | admin | `quality_auto, pinned_level, budget_kbps, max_viewers` (1 to 100, D266), `audio_enabled, reset_edid_fallback, edid_profile, edid_color` (`auto` or `rgb`, D95), `edid_force` (offer only the chosen mode, D142), `card_mode` (`auto` or like `1920x1080@30`, D212), `max_mode` (`auto`, `1080p30`, `1080p60`, `1440p60`, `2160p30`), `second_stream` (`auto`, `on`, `off`: `on` is refused with the reason if the encoder cannot make two streams) and `encoder_mode` (`auto`, `software` or an element like `nvh264enc`, both D216). An encoder that does not work, or that has no test result yet, is refused (400). GET also returns `encoder_limit` (as in `/api/system/encoders`), `encoder_choices [{value, label}]`, `encoder_testing` (the tests go on, so the choices are not complete), `encoder_config` (the config file), `second_note` (why there can be no light stream now, or null) and `encoder_instead` (why the selected encoder is not in use, or null). GET returns `card {mode, modes}` with a USB or PCIe capture card, else `null`. `edid_profile` is one of `720p-auto` (default, D94), `auto`, `720p30`, `1080p30`, `1080p25`, `1080p24`, `720p60`, `720p50`. The computer/DVR modes are `1600x900p60`, `1440x900p60`, `1280x1024p60`, `1280x960p60`, `1280x800p60`, `1024x768p60`, `800x600p60` (D133). Saving `edid_profile` re-sends the EDID so the source re-detects (D45). GET also returns `edid_fallback`, `edid_learned`, `edid_active` and `edid_choices` `[{value, label, aspect?}]` (`aspect` like `5:4` for every fixed mode) and `board_limit {max_bitrate_kbps, max_fps, max_fps_1080, lifted}`. `beyond_board_limit: true` asks `video.board_limit` (409, kept for this board, checked before anything is written), `false` goes back within the board's limits |
| `POST /api/input/rescan`, `/api/input/restart` | admin | HDMI rescan / pipeline restart |
| `GET /api/wifi`, `POST /api/wifi/scan\|connect\|forget`, `POST /api/hotspot[/start\|/stop]` | settings.view / network.manage, **elev** | Wi-Fi and setup hotspot. `GET /api/wifi` also reports `wifi_present`, `hotspot_available` and, when it is not, `hotspot_unavailable` (the reason: no Wi-Fi interface, or no access-point mode, D70). `POST /api/hotspot/start` fails with that reason. `POST /api/wifi/connect {ssid, password?, hidden?}`: `hidden: true` joins a network that does not broadcast its name. `POST /api/hotspot {ssid?, password?, reset_ssid?}`: an empty `ssid` or `password` keeps the saved one. `reset_ssid: true` drops the saved name, so the default is used again |
| `POST /api/network/radio` | network.manage, **elev** | Exactly one of `{wifi: "on"\|"hotspot"\|"off"}` and `{bluetooth: true\|false}` (D220). Wi-Fi off needs a network cable that works. `GET /api/wifi` has `wifi_choice` and `bluetooth`. `null` is for no radio: then `bluetooth_unavailable` gives the reason |
| `GET /api/ssh/users`, `GET /api/ssh/keys?user=` | **elev** | Linux users and keys (read) |
| `POST /api/ssh/keys`, `/api/ssh/keys/delete`, `GET /api/ssh/keys/download`, `POST /api/ssh/keygen`, `POST /api/ssh/settings` | **elev** | SSH management. `keygen {user, key_type?: ed25519 (default) \| ecdsa-p256 \| ecdsa-p384 \| rsa-3072 \| rsa-4096, passphrase?, comment?, authorize}` → `{private_key, public_key, fingerprint, file_name, encrypted}`. Generated in RAM, private key returned once. The passphrase is applied in-process (never on a command line), never stored or logged. `settings` refuses `root_login` `prohibit-password` or `no` when that leaves no way to root (D189). It refuses `password_auth: false` when no SSH key lets anyone in. The key of root counts only if root may sign in with it after the change. `delete` refuses the last SSH key on the device while SSH password login is off |
| `POST /api/linux-users`, `/delete`, `/password` | **elev** | Linux accounts. `delete` refuses the account with the last SSH key while SSH password login is off. It also removes the account from the web terminal (audited `terminal.settings`). The answer has `warning` when the account is deleted, but its home folder stays (for example, the folder has another owner). The audit entry has the same text |
| `GET /api/files/list?path=` | **elev** | Directory listing |
| `GET /api/files/download?path=`, `POST /api/files/upload?path=&overwrite=` (raw body + `Content-Length`), `POST /api/files/mkdir\|rename\|delete` | **elev** | File manager (whole filesystem, as root). `mkdir` takes `{path}` or `{path, name}`: `name` is one folder name (trimmed, no `/`, not `.` or `..`) joined to `path`. The image in the virtual drive, and a folder that holds it, cannot be deleted, renamed or replaced |
| `GET /api/files/view?path=` | **elev**, files.read | Show a file (item 9). The path rules are the same as for a download (absolute, no `.`/`..`, TapKVM's own data sealed, a link resolved before it is checked). The answer is inline, with byte ranges as for `/api/recording/view`. The type comes from the extension (text, png/jpeg/gif/webp, pdf, mkv/webm/mp4), web pages and SVG only ever as `text/plain`, other files as an attachment. Every answer has `X-Content-Type-Options: nosniff` and `Content-Security-Policy: sandbox; default-src 'none'; …; frame-ancestors 'self'`. Audited `file.view` |
| `GET /api/backups` | settings.view | The backup list (D107): `{dir, backups: [{name, size, created, kind: manual\|scheduled, version, encrypted, recovery, this_device, damaged?}], running, recovery_set, cipher, aes_hw, max_age_days, schedule…}` |
| `POST /api/backups` | **elev** | Make a backup by hand, in the background (`{started}`). Listed when done, kept until deleted |
| `GET /api/backups/download?name=`, `POST /api/backups/delete {name}` | **elev** | One backup from the list, by name only |
| `POST /api/backups/restore {name, passphrase?}` | **elev** | **Prepare** a restore (D108). The backup is decrypted, unpacked and checked in a folder of root (`/var/lib/tapkvm-restore`). Nothing is changed. It answers `{token, report: {version, created, kind, host, board, os, encrypted, entries, hostname, linux_accounts, wifi_profiles, kept_settings: [{key, backup, kept}], warnings}, fresh_install, default_identity}`. The passphrase is needed only for a backup made on another device |
| `POST /api/backups/restore/apply {token, identity: keep\|backup}` | **elev** | Apply a prepared restore (within an hour). `keep`: this device's accounts, second factors, Linux accounts and hostname stay. `backup`: the backup's. Always: every session ends and every paired app is revoked. The service restarts. If it is not answering within 90 s, everything is put back and `backup.restore_failed` is audited |
| `POST /api/backups/upload` (raw `.tapkvmbak` body) | **elev** | Add a backup file to the list (D112). It is stored in the backup folder only if it is an encrypted TapKVM backup with a readable header. Its name comes from that header (`…-uploaded.tapkvmbak`, never pruned) → `{name, size, kind: "uploaded", created, version, host}`. The same backup twice, or anything else, is refused. Audited `backup.upload` |
| `POST /api/backups/recovery {passphrase \| null}` | **elev**, security.manage | Set (12+ characters) or remove the recovery passphrase. Argon2id-derived key kept root-only, never the passphrase |
| `POST /api/system/restore` (raw `.tapkvmbak`, header `X-Backup-Passphrase` when needed) | **elev** | Prepare a restore of an uploaded file. An older plain `.tar.gz` is refused (D133). Same answer as `/api/backups/restore`, then `/api/backups/restore/apply` |
| `GET /api/update` | settings.view or system.manage | `{running_version, channel, package, state, busy, log[], current, previous, keys[]}`: `channel` is how TapKVM was installed: `installer`, `deb` or `rpm`. `package` is what apt or dnf has on record: `{manager, version, in_step, held, running, note}`, and null for `installer` (D224). The other fields give the installed and previous release and how the last update went. `state.status` is `applying`, `done`, `rolling-back`, `failed-rolled-back`, `rolled-back`, `rollback-failed` or `interrupted` (the job stopped without a result). They also give its installer log (lines that mention a password are hidden) and the trusted signing keys (D89) |
| `POST /api/update[?risk_ack=]` (raw `.tapkvmpkg` + `Content-Length`) | **elev** | Check (signature, checksums, paths, CPU, version), unpack, keep a database copy and start the update job. `{release, state}`. TapKVM restarts. The job goes back by itself if TapKVM does not answer within 2 min. An older package asks `update.downgrade` (409) |
| `POST /api/update/rollback` | **elev** | Go back to the previous release and its database copy, not further than 1.2.0 (D172) (audit entries made since are carried over). A copy of the database of now stays with the release that TapKVM leaves. A damaged previous release or copy changes nothing: the state is then `rollback-failed` |
| `GET /api/update/github` | settings.view or system.manage | Ask the configured GitHub repository for its newest release (D133): `{repo, latest, running, newer, published, notes_url, package: {name, size}?, installable, reinstallable, checked}` (`reinstallable`: the newest release is the one running and has a package here, D163). 502 with a message when no repository is set or GitHub cannot be reached. `GET /api/update` also carries `installs[]` (every version change: `{version, from, at, how}`) and `github: {repo, setting, built_in, auto, last}`: `repo` is the one in use, `setting` what the admin saved (empty = the build's, `off`), `built_in` the build's own (D138). `auto`: it installs by itself at night (true when nobody saved a choice, D199) |
| `POST /api/update/github {reinstall?}` | **elev** | Download the newest release's package for this device and install it like an upload (same checks). `{release, package, state}`. Audited `update.github`. With `reinstall: true` (D163) it installs the release that runs again, audited `update.github.reinstall`. Refused when a newer release is out (update instead) and never an older one |
| `POST /api/update/github/settings` `{repo, auto}` | **elev** | The repository (`owner/name`, empty = the one the build names (D138), `off` = none) and whether the box installs a newer release by itself at night (D199). Audited |
| `GET /api/system/diagnostics` | **elev** | Diagnostics bundle (.tar.gz). Includes `hardware.json`, the full hardware inventory (D122) |
| `POST /api/system/flush` | admin | Write the RAM DB to the system disk now (verified) |
| `POST /api/system/reboot\|restart {risk_ack?}` | **elev** | Power actions. Everything only in memory is saved to the system disk first. If that save fails: 409 `reboot.unsaved` (asked every time). A reboot during the system updates: 409 `reboot.updates` (D197) |
| `POST /api/backup/schedule {schedule: off\|daily\|weekly, dir, keep}` | **elev** | Scheduled backups through netd into `dir` (USB recommended). Returns the backup status. The server refuses a folder on a network share or USB drive that is not mounted (400 "`<name>` is not mounted"). It also refuses a share that is not in the share list. With `off`, the folder is not a reason to refuse |
| `POST /api/backup/run` | **elev**, system.manage | One scheduled backup now (waits for it) → `{name, path, size, kind, removed, not_removed}`. Audited `backup.run`. Each scheduled backup also leaves one `backup.created` entry from `system`, with the names of the old backups that it deleted or could not delete. A failed one is audited once for each reason |
| `GET /api/alerts`, `POST /api/alerts {…}` | admin / **elev** | Alert destinations (`webhook_url, ntfy_url, smtp_url, smtp_user, smtp_password, email_from, email_to, min_level, address_change`) and `syslog_target, syslog_min_level`. The SMTP password is never returned (`smtp_password_set`). An empty `smtp_password` keeps it, `clear_smtp_password: true` removes it. `email_to` is stored with each address once. A new `http://` webhook/ntfy URL or a new `syslog_target` asks `forward.cleartext` (409, `risk_ack`). Audited: of each address only the scheme, host and port |
| `POST /api/alerts/test` | admin | Send a test alert → `{results: [{channel, ok, error}]}` |
| `GET /api/recording` | admin | `{status, dir, dir_ok, dir_error, ram_dir, files: [{name, size, modified}]}` |
| `POST /api/recording/start {dir?, max_minutes?, segment_minutes?, ram_limit_mb?, risk_ack?}`, `POST /api/recording/stop` | admin (recording.manage) | Server-side recording to Matroska. A folder on a network share or USB drive that is not mounted is refused first (400 "`<name>` is not mounted", never the wear question). A share that is not in the share list is also refused. A folder on an SD card, eMMC or unknown system disk asks first (409 `recording.wear`, once per folder. Nothing is created before the answer). `ram_limit_mb` above 100 (at most half the memory) asks `recording.ram_cap`. Both answer `{ok, active}`: the state after the request (start: `true`, stop: `false`) |
| `GET /api/capabilities` | dashboard.view | The probed hardware: `{usb, capture, encoder, audio, hotspot}`, each `{present, reason}` (above) |
| `GET /api/risk` | settings.view | The kept accepted risks: `{accepted: [{code, title, target, by, at, reason}]}` |
| `POST /api/risk/reset {code, target?}` | **elev**, settings.manage | Forget one: the action asks again next time. The target of `video.board_limit` is the board, and this board when it is left out. Audited `risk.reset` |
| `GET /api/recording/download?name=`, `POST /api/recording/delete {name}` | admin | Recorded files |
| `GET /api/recording/view?name=` | recording.manage | A recording inline (`video/x-matroska`) for the browser's player, also while it is written: one `Range: bytes=…` → 206 with `Content-Range`, past the end → 416 `Content-Range: bytes */<size>`. Open-ended ranges come in parts of at most 8 MiB. Audited `recording.view` |
| `GET /metrics` | metrics token or settings.view | Prometheus text (format 0.0.4) |
| `POST /api/metrics/token {disable?}` | **elev** | New scrape token (shown once) or disable token access |
| `POST /api/system/tls {cert_pem, key_pem}`, `POST /api/system/tls/self-signed` | **elev** | Use your own certificate / go back to the self-signed one. The server restarts. Pinned clients must trust it again. `self-signed` answers 400 when the box already uses its self-signed certificate |
| `GET /api/clock` | admin | `{status: {now, now_ms, synced, trusted, implausible, last_fix, warning}, https_enabled, https_sources, ntp_servers, browser_fix, last_good}` |
| `POST /api/clock/settings {https_enabled?, https_sources?, ntp_servers?, browser_fix?}` | **elev** | Time sources (D40) |
| `POST /api/clock/set {client_time_ms}` | **elev** | Set the clock from the browser. Refused while NTP-synchronised |
| `POST /api/clock/sync` | admin | Refresh NTP servers (DHCP/gateway/extra) and try HTTPS time once |
| `GET /api/client/update?platform=&version=` | any | `{available, version?, size?, sha256?, url?, fetching?}` for a newer published client build. `fetching: true`: the box downloads a newer build now, so ask again later |
| `GET /api/client/download/{platform}` | any | The build (octet-stream). Builds for macOS are `macos-aarch64` only (D147). `universal` was accepted before 1.0.15. An ARMv7 client may get the ARMv6 build, and a client that sends `arm` always gets ARMv6. Clients of 1.0.14 and older may add `-headless`. The box still accepts it and serves an uploaded build. But no release has one since 1.0.15 (D144), so the box fetches none for it. Platforms: `<os>-<arch>`, os `linux\|macos\|windows`, arch `x86_64\|aarch64\|armv6\|armv7\|riscv64\|arm`. Also `linux-<x86_64\|aarch64\|armv7>-compat`, the client for older Linux systems (D153) |
| `GET /api/client/builds` | admin | Published builds in `<data_dir>/clients/` |
| `GET /api/ha` | admin | Home Assistant (D43): `{rtsp_enabled, rtsp_port, rtsp_allow_public, mqtt_enabled, mqtt_host, mqtt_port, mqtt_user, mqtt_password_set, mqtt_prefix, allow_control, rtsp_url, rtsp_status, mqtt_status, node_id, logins: [{id, label, username, created, last_used, last_ip, streaming}]}` |
| `POST /api/ha {…}` | **elev** | Change any of the settings above (`mqtt_password` is write-only, empty keeps it, `clear_mqtt_password: true` removes it) |
| `POST /api/ha/logins {label}` | **elev** | New stream-only login → `{id, username, password, rtsp_url, rtsp_url_with_login}`. The password is shown once |
| `DELETE /api/ha/logins/{id}` | **elev** | Revoke a login. Its live streams end → `{streams_ended}` |
| `GET /api/kvm` | admin | Remote keyboard/mouse (D44): `{enabled, mouse_mode, rel_step, rel_scale, usb_speed, usb_power, usb_ma, media, layout, layouts, type_delay_ms, jiggle_secs, adapter, serial_port, serial_baud, adapters: [{id, label, serial, default_baud}], ports: [serial devices present], bauds, board_usb_ports: [those that are the USB port of an Arduino or similar], port_warning, adapter_advice (which adapter fits the voltage of the board), adapter_needed (the board has no USB device port), adapter_info: null \| {ok, description, usb_connected} \| {ok: false, silent: true, note} \| {ok: false, busy: true, error} \| {ok: false, error}, available, note, unconfirmed (`note` only says that the adapter gave no answer, D201), help, usb_state, controller, usb_layout, split_clicks, firmware: {packaged, busy, percent, asked, pico}}`. `firmware` (D248): the version in this server, how far an update is, and `pico`: what the board said, or null |
| `POST /api/kvm` | elevated | Change `enabled`, `mouse_mode` (`absolute`/`relative`), `rel_step` (1–127), `rel_scale` (0.1–10), `usb_speed` (`full`/`high`/`super`), `usb_power` (`self`/`bus`), `usb_ma` (2–900, capped at 500 below super speed, default 500 with `bus`, else 100). Re-creates the USB gadget when on/off, the mouse type, speed, power or current changes. External adapter (D72): `jiggle_secs` (0–3600: keep-awake mouse movement while nobody controls, 0 = off, D77). `media` (true/false: add the virtual-media drive, D74). `layout` (`us`/`uk`/`de`/`fr`/`es`/`it`) and `type_delay_ms` (0–200) for typed text (D73, `GET` also lists `layouts: [{id, name, missing}]`). `adapter` (`gadget`/`ch9329`/`bridge`), `serial_port` (a tty under `/dev`, or empty), `serial_baud` (9600/19200/38400/57600/115200). A serial adapter removes the gadget and the root helper hands that port to the server. `null` for `rel_step`, `rel_scale`, `usb_ma`, `type_delay_ms` or `jiggle_secs` puts the default back (audited as `…=default`). `usb_layout` (`device`/`computer`: the USB device that a bridge shows, D246) and `split_clicks` (true/false) → settings + `gadget` (or `gadget.error`) |
| `POST /api/kvm/speed` | elevated | `{baud}`: store another line speed in a CH9329 module and use it (D247). 400 for another adapter |
| `POST /api/kvm/firmware` | elevated | `{action: "check"\|"update"\|"bootsel"}` for a bridge on a Pico (D248) → `{board, version, packaged, current, note}`. `update` installs the firmware of this server over the serial wires. `bootsel` opens the USB drive of a Pico that is in a USB port of this box. 400 with the reason while somebody has control, with one-way wiring, or with a board that has no starter program |
| `GET /api/console` | settings.view | Serial console of the source (D76): `{enabled, port, baud, ready, note, in_use, ports, bauds}` |
| `POST /api/console` | elevated (security.manage) | `{enabled, port, baud?}` |
| `POST /api/console/token` | elevated (console.use) | `{token}`: single use, 60 s |
| `GET /api/console/ws` | token | WebSocket. First message `{"token": …}`. Then binary = bytes both ways. Browser text `{"break":true}` sends a serial BREAK. Server text `{"closed": reason}` at the end |
| `GET /api/power` | power.control or settings.view | Power control (D75): `{state: "on"\|"off"\|"unknown", actions: [{id, label, available, disruptive}], can_edit, wol_mac, wol_broadcast, gpio_chip, chips, button_chip, reset_chip, led_chip, led_bias, button_line, reset_line, led_line, button_active_low, led_active_low, press_ms, long_ms, pins_paused: {was, now}\|null, board_defaults: {board, button, reset, led: {chip, line, pin}\|null, serial: {uart, pins, note}\|null}}`. Chips may be labels (D134) |
| `POST /api/power` | elevated (security.manage) | Change those settings. `null` or `""` clears one. The three lines (chip and line) must differ. After the card moved to another board, `pins_paused` is set and no pin is used. `confirm_pins: true` ends that (D193) |
| `GET /api/power/gpio` | elevated (security.manage) | The board's GPIO chips and lines through the root helper (D134): `{chips: [{chip, label, count, lines: [{line, name, used, consumer}]}], board_defaults}` |
| `POST /api/power/test-led` | elevated (security.manage) | Read a power-LED line before saving it (D134): `{chip, line, active_low, bias}` → `{active}`. Drives nothing |
| `GET /api/firewall` | settings.view or security.manage | Firewall (D84): `{available, backend: "nftables"\|"iptables"\|null, active, enabled, auto: [rule], custom: [rule], ssh_port, pending_secs, confirm_secs, other: [name]}`. A rule is `{port, proto: "tcp"\|"udp", from, note}`. `note` is at most 48 letters, digits, spaces and `._-:/`, anything else is refused (400 `note: …`), never rewritten |
| `POST /api/firewall` | elevated (security.manage) | `{enabled, rules: [rule]}`: applied at once, **undone after `confirm_secs`** unless confirmed |
| `POST /api/firewall/confirm` | elevated (security.manage or compliance.fix) | Keep the waiting change (the caller proves it can still reach the device) → `{confirmed, enabled}` |
| `GET /api/admin-page` | any signed-in session | The admin page from the apps (D185): `{remote, locked, tunnel, can_open, can_change, totp_enabled}`. `remote` is the switch *Admin page over the internet*. `locked`: root locked it on the box (D188) |
| `POST /api/admin-page/open` | an app sign-in of an account with admin-page access | `{code?, password?}` gives `{session, ttl}`: a page session for the local proxy of the app. It ends with the app's sign-in. Through the tunnel the switch must be on, and the account's authenticator code is necessary (its password when it has no authenticator). Without it the answer is 401 `confirm_required` with `totp` |
| `POST /api/admin-page` | security.manage: elevated on the admin page, `code` or `password` from an app | `{on, code?, password?}` changes the switch. Off ends each page that is open through the tunnel. On answers 403 while root has it locked (D188) |
| `GET /api/tunnel` | settings.view or security.manage | Remote access through Cloudflare (D159): `{enabled, host, task, helper: {available, configured, running, connected, version, log}}`. `task`: the bell item of the request that turns remote access on now, else `null`. `configured`: a token is on the box. While `task` is set, `configured` can be `true` before `enabled`. `connected` is `null` while cloudflared runs but its log no longer tells the state. The token is never returned |
| `POST /api/tunnel` | elevated (security.manage) | `{enabled: true, host, token}` turns it on. The root helper installs cloudflared if needed, writes the token and starts the tunnel. The answer is 202 `{task}` at once. The bell item and the audit entry give the outcome (D161). A second request with the same values gets the same task while it runs. With another hostname or token the answer is 409. `{enabled: false}` stops it and deletes the token. When the helper cannot stop it or cannot delete the token, the answer is an error and remote access stays on (D175). The hostname must be a plain hostname (`kvm.example.com`). The token is checked by the helper and never stored by the server or written to the audit trail |
| `GET /api/notices` | any admin page sign-in | The bell (D161): `{items, unread}`. Each item `{id, kind: task\|alert, actor, title, link, state: running\|ok\|failed\|warn\|error, step, progress, result, count, created, updated, finished, read}`, newest first. An item is listed to its starter and to whoever holds the permission it needs, as their permissions are now. Dismissed ones are left out. `GET /api/status` carries `notices: {unread}` |
| `POST /api/notices/read` `{ids \| all}` | any admin page sign-in | Mark items read for the caller. An item the caller may not see is 404 |
| `POST /api/notices/dismiss` `{ids \| all}` | any admin page sign-in | Hide items for the caller only |
| `POST /api/tunnel/update` | elevated (security.manage) | Update cloudflared now (as the daily job `tunnel_update`) |
| `POST /api/power/action` | power.control | `{action: "wake"\|"press"\|"force_off"\|"reset"}` → `{ok, message}`. `force_off` and `reset` need elevation |
| `GET /api/kvm/media` | kvm.media | Virtual media (D74): `{enabled, available, note, inserted: null \| {name, cdrom, read_only}, images: [{name, size, modified}], free_bytes, dir, cdrom_max_bytes}` |
| `POST /api/kvm/media/insert` | elevated | `{name, mode?: "cdrom"\|"disk", read_only?}`: put an image from the library in the drive. Default: CD-ROM for `.iso`, read-only |
| `POST /api/kvm/media/eject` | kvm.media | Empty the drive |
| `POST /api/kvm/media/upload?name=&overwrite=` | elevated | Body = the image file (`Content-Length` required). `.iso`/`.img` only → `{uploaded, bytes}` |
| `DELETE /api/kvm/media/images/{name}` | elevated | Delete an image (not the one in the drive) |
| `GET /api/kvm/macros` | kvm.control | `{macros: [{name, script?}], can_edit, layout}`. `script` only for those who may change them (`security.manage`) |
| `POST /api/kvm/macros` | elevated | `{name, script}`: add or replace a macro (D73). Lines: a key or combination, `type <text>`, `wait <ms>`. 400 with the line number if it does not parse in the source's layout |
| `DELETE /api/kvm/macros/{name}` | elevated | Delete a macro |
| `POST /api/kvm/test` | elevated | Ask the keyboard/mouse device whether it is there (sends the source no input). Serial adapter → `{ok, description, usb_connected, adapter, serial_port}` or `{ok: false, silent: true, note, …}` when the port works but nothing answers (normal with one-way wiring, D201), or `{ok: false, error, …}` for a fault. `busy: true` goes with an error that clears by itself: read `adapter_info` of `GET /api/kvm` again. The board's own port → `{ok, usb_state, adapter: "gadget"}` |
| `POST /api/kvm/release` | admin | End whoever is controlling → `{released}` |

## 5. Home Assistant (D43)

Both parts are off by default and configured in Settings → Integrations → Home Assistant.

**Camera: RTSP 1.0** on `rtsp://<box>:8554/stream` (port configurable, ≥ 1024):
- Methods: `OPTIONS` (no login), `DESCRIBE`, `SETUP`, `PLAY`, `GET_PARAMETER`/`SET_PARAMETER` (keep-alive), `TEARDOWN`.
- Login: HTTP **Digest** (MD5, with or without `qop=auth`) against a Home Assistant login. Realm `TapKVM`. Stateless nonces valid 5 min (`stale=TRUE` after). No Basic auth. Wrong logins count against the per-IP limit (20 / 10 min, then `403`).
- SDP: it has the parameter sets of the current picture (`sprop-parameter-sets`). They are not in the SDP if that picture is above 1080p30, because this session gets a smaller one. Each keyframe has its own parameter sets.
- Transport: **TCP interleaved** (`RTP/AVP/TCP;interleaved=a-b`, recommended) or **UDP unicast** (`RTP/AVP;unicast;client_port=a-b`. RTP/RTCP go only to the RTSP peer's IP and `destination=` is ignored. A UDP client must send RTCP or RTSP keep-alives at least every 90 s). Multicast gets `461`. When a Transport header lists several options, the first supported one wins.
- Tracks: `trackID=0` H.264 (PT 96, RFC 6184, packetization-mode 1, FU-A above 1400 bytes, SPS/PPS in the SDP and in-band). `trackID=1` Opus (PT 97, RFC 7587, `opus/48000/2`), present when audio is enabled. RTCP sender reports every 5 s for A/V sync.
- Only home-network/VPN addresses (RFC 1918, 100.64/10, link-local, ULA, loopback) unless public addresses are allowed. At most 4 signed-in connections (4 for each address, signed in or not). Each counts as a viewer.

**Status card: MQTT 3.1.1** to the configured broker (plain TCP, user/password), Home Assistant discovery under `<prefix>` (default `homeassistant`):
- Device `tapkvm_<10 hex>` (random, kept in the DB). Discovery: `<prefix>/<sensor|binary_sensor|switch|button>/<id>/<object>/config` (retained).
- `tapkvm/<id>/availability`: `online` / `offline` (retained, last will `offline`). When the status card goes off, or uses another broker or prefix, the box sends `offline`. Then it deletes all its retained messages, also this one.
- `tapkvm/<id>/state` (retained, every 30 s and within 2 s of a change): `{signal, input, resolution, viewers, audio, temperature, power_problem, power_flags, wifi_dbm, recording, source_power}`.
- Commands (only with "Allow control"): `tapkvm/<id>/recording/set` `ON`/`OFF`, `tapkvm/<id>/rescan/press` `PRESS`, `tapkvm/<id>/power_wake/press` `PRESS`, `tapkvm/<id>/power_button/press` `PRESS`. Audited as actor `homeassistant`. Refused commands are audited once in 10 minutes.

The plain-HTTP port (80) only redirects to HTTPS. On the setup hotspot (10.42.0.0/24) it serves the Wi-Fi setup page: `GET /` (with its files in `/assets/`), `GET /api/setup/status`, `POST /api/setup/scan`, `POST /api/setup/connect {ssid,password}`. If the port is not free at the start, the server tries again each 30 s. `GET /api/setup/status` answers only `{networks: [{ssid, signal, security}], last_error, connecting, mode, server_name}` (no saved networks, addresses or events: the page has no sign-in). After Connect the page asks for it every 5 s and shows `last_error` and the form again when the join failed.

## Through the tunnel (D174)

The tunnel's listener (`tunnel.rs`) serves only the routes the apps use. Every other path answers 404, as an unknown path does:

| Method | Path |
|---|---|
| `GET` | `/api/info` |
| `POST` | `/api/login` (with `device` only, else 403) |
| `POST` | `/api/pair` |
| `GET` | `/api/stream` (app sign-ins only: `device` tokens) |
| `GET` | `/api/client/update` |
| `GET` | `/api/client/download/{platform}` |
| `GET`, `POST` | `/api/admin-page` |
| `POST` | `/api/admin-page/open` |

A tunnelled request carries no cookie: the server removes the `Cookie` header, so a sign-in of the admin page opens nothing through the tunnel. The one exception is a session from `POST /api/admin-page/open` that was made through the tunnel, while the switch is on (D185). With it, all the other paths answer too.

Each audit entry made through the tunnel ends in ` (through the tunnel)` (D175). Wrong sign-ins and wrong pairing codes through the tunnel also count toward limits for all tunnelled clients together: 100 sign-ins and 30 pairing codes in 10 minutes (D175). The per-address limits key an IPv6 address by its /64 network. This includes the camera (RTSP) sign-ins.

The limits for one account (10 wrong sign-ins, 5 wrong authenticator codes) are separate for the tunnel and the private network. Thus wrong sign-ins from the internet do not lock the account at home. Wrong pairing codes through the tunnel do not cancel the open codes. The tunnel has limits for its connections, because each person who knows the hostname can open one (D191):

| Limit | Value | Then |
|---|---|---|
| Connections at once, together | 32 | 503 |
| Connections at once from one address (IPv6: one /64 network) | 16 | 429 |
| Time for the TLS handshake | 15 seconds | The connection closes |
| Time for a complete request head, the first and each next one | 30 seconds | The connection closes |
| Time for the body of an app's request | 15 seconds | 408, and the connection closes |
| Size of the body of an app's request | 64 KiB | 413 |

An open stream counts as a connection. Inside the tunnel the box speaks HTTP/1.1 only.

