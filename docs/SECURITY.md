# TapKVM security

Controls follow the *spirit* of SOC 2 Type II (D33). **TapKVM is not certified.**

## Secure defaults (D142)

What a fresh install does before anyone changes a setting. Everything here is
checked by tests; the setting names are those of `tapkvm-server admin config`.

| Area | Default |
|---|---|
| Admin page | HTTPS only on port 443; port 80 only redirects (and serves the setup page to hotspot clients). Self-signed certificate made on the device; apps pin its fingerprint (D41) |
| First account | `init` makes the admin with a random password, printed once and saved root-only; no default password anywhere |
| Setup hotspot | A random 16-character password per device unless one is chosen at install (D141) |
| Sign-in | 20 failures per address and 10 per account in 10 minutes lock that address or account (sign-ins from an address the account used before are exempt from the account lock); passwords at least 8 characters, checked against common ones (`auth.password_min_length`, D135) |
| Sessions | 12 hours at most, signed out after 30 minutes idle, elevated mode 20 minutes (`session.*`); every serious change needs elevation |
| Second factor | Available to every account; `auth.require_totp` makes it a must for accounts that can elevate (off by default so the first sign-in works) |
| Secrets at rest | Authenticator secrets and other credentials in the database are encrypted with a device key (bound to a TPM when one is present, D135); backups are encrypted (D107) |
| Off until turned on | Remote keyboard/mouse (`kvm.enabled`), serial console, web terminal, Remote Desktop, VNC, Home Assistant camera and MQTT, unencrypted LAN video (`stream.plain_lan`, which also fails a security check) |
| Network reach | Remote Desktop, VNC and the RTSP camera answer only home-network and VPN addresses (D43); refusals are logged once per address and window (D142) |
| Outgoing connections | None except the update check of a build that names its repository (D138); alerts, log forwarding and Home Assistant only when set up |
| Updates | Only packages signed with a trusted key; the admin page refuses its own updates on .deb/.rpm installs (D134) |
| Audit trail | On for everything serious, hash-chained, kept a year (D33) |
| Root work | Only in the root helper, reachable by root and the service account (D85) |
| Production builds | No login codes (D49) and no fault-injection or plain-HTTP switches (`dev-tools`, D142); capture helpers can't write core dumps (D136) |

## System hardening (D102)

Security checks offers fixes for the Lynis findings that suit an appliance; see DECISIONS.md D102 for the list, what each writes, and what is left alone on purpose (USB storage, IP forwarding, password ageing). Applied items are re-checked daily and put back if they change; every re-apply is in the audit trail.

Four of those come with their own page (D119): fail2ban (Security checks → Fail2ban: bans, unban, limits), needrestart (System → Restarts), apt-listbugs (on the Packages card) and libpam-tmpdir (on the Web terminal card). Conflicts are handled in code: needrestart never restarts TapKVM or the network stack, package runs TapKVM starts never stop for needrestart or apt-listbugs questions, fail2ban never bans the device itself and keeps its own firewall table, and removing a tool from its page tells the daily job not to reinstall it.

## Threat model in one paragraph

- TapKVM runs on a LAN, or behind a router-level VPN such as Tailscale (D26).
- An **admin login is root on the Pi** (D23/D24): the GUI manages SSH keys, Linux users, files and updates. Protect admin accounts accordingly.
- Viewers can only watch, and only through the native apps (D27).
- An app sign-in can't call the admin API. Over its stream connection it may, with the matching permission: control the source (`kvm.control`), wake it or press its power button (`power.control`), change the mouse type while it holds control, and choose the quality level (`settings.manage`) (D125). None of these on the unencrypted video link; all audited.
- All traffic is TLS with a self-signed certificate that clients **pin** (D4). An attacker on the network can't read or alter streams or passwords, and can't impersonate the server once a client has pinned it. TLS 1.3 and 1.2 only (rustls with `ring`); on CPUs without AES hardware the server prefers ChaCha20-Poly1305, which is equally strong and 15× faster there (D59).
- **Certificate warnings (D41):** first contact and any later change show a warning with the fingerprint(s) and **Accept** / **Reject**; nothing is accepted silently. A changed certificate stops the stream until the user decides (non-interactive runs refuse; `--fingerprint` accepts only an exact match).
- The first contact (trust on first use) is the moment to compare fingerprints.

## Accounts and sign-in

- **Passwords:** argon2id (8 MiB, t=2, tuned for the Pi Zero W), checked in constant time. Unknown usernames take the same time as wrong passwords.
- **Rate limiting:** 20 failures per IP and 10 per username within 10 minutes → `429`. Separately, **5 wrong authenticator/recovery codes per user per 10 minutes** (sign-in, elevation, turning TOTP off); a correct password does not reset this. Every failure is audited.
- **TOTP (D29):**
  - optional for each admin;
  - RFC 6238 (SHA-1, 30 s, 6 digits, ±1 step);
  - a code can't be used twice;
  - required at sign-in once enabled;
  - turning it off needs an elevated session *and* a valid code.
- **Recovery codes (G3):** enabling TOTP issues 10 one-time codes (`xxxxx-xxxxx`, ~49 bits each). Only SHA-256 hashes are stored. A code works anywhere a TOTP code does (sign-in, elevation, turning TOTP off), is audited (`totp.recovery_code`), and a warning is logged when ≤ 2 are left. A new set needs elevation; the codes are deleted with TOTP.
- **Lost authenticator:** use a recovery code, or over SSH run `sudo tapkvm-server admin totp reset <user>`. **Lost TOTP and lost SSH access = locked out** (by design). Recovery is re-flashing, or restoring a backup that has a known admin.
- **Elevation (D30):** very serious actions need a fresh TOTP code, or the password for admins without TOTP. That unlocks a **20-minute** elevated session (adjustable 5–60 min, D56); "Lock" ends it early. Setting up the authenticator needs it too (otherwise an unlocked browser could enrol the attacker's phone). Covered actions:
  - SSH and Linux users;
  - files and backups;
  - restore, update, reboot;
  - admin-account changes and turning TOTP off.
- **Sessions:**
  - web: 12 h maximum, **30 min idle timeout** (both adjustable within 1–24 h and 5–120 min, D56), cookie `HttpOnly; Secure; SameSite=Strict`, plus a CSRF token on every state-changing request;
  - app device tokens: 90 days by default (adjustable 1–365 days, Settings → Security → Sign-in sessions → *App sign-ins last*, D115), revocable per device;
  - web sessions live only in RAM.
- **Pairing codes:** 6 digits, 10 minutes, single use, in RAM only. After 50 wrong codes in 10 minutes from all addresses together, every open code is cancelled. A code for someone else who can use the admin page needs `users.manage` and elevation.
- **Permissions (D49):** 27 permissions in 8 built-in groups (Viewer, Operator, Auditor, Security officer, User manager, System administrator, Remote desktop user, Administrator) plus custom ones. Read on every request, so changes apply at once. **App tokens can only watch** (and use remote control with `kvm.control`); the admin API needs a signed-in web session. Live video, the browser preview, remote control and the live log re-check the sign-in every 5–10 s and end when it ends or the permission is removed.
- **Break-glass sign-in codes (D50):** development builds only (`--features login-code`); root-only; single use; 10 minutes; audited. Production builds don't contain the endpoint.
- **Session review (G4):** Settings → Security → *Signed-in sessions* lists web sessions (IP, browser, idle time) and app sign-ins. Sign out any one (another *admin's* needs elevation; a signed-out app is disconnected immediately) or "everywhere else". Session IDs shown are hash prefixes; tokens are never exposed.
- **Clock (G2):** TOTP, certificate validity and audit times need a correct clock. The dashboard warns while the kernel says NTP is not synchronised or the time is implausible; TOTP errors mention it.
- **Clock correction (D40):** only netd (root) sets the clock, never while NTP is synchronised. HTTPS time needs ≥ 2 agreeing sources (unverified TLS only forward). An admin's browser time is used only after a correct password, only for admin web sign-ins, and only while the server clock is untrusted. Automatic corrections only move the clock **forward**, never below the last trusted time, and — unless a TOTP code verified at the browser's time vouches for it — by at most ~a year; a TOTP code valid at the server's own time proves the server clock and the browser is ignored. Backward or larger moves need the elevated button. While the clock is untrusted nothing is pruned by age (sessions, logs, audit), and a backward correction clamps stored TOTP steps; TOTP is then checked at the browser's time with the normal ±1 step window and replay protection. All corrections are audited (`clock.set`).

## Audit trail (D33)

- **Recorded for every security-relevant action:** time, actor, source IP, action, target and result. That includes:
  - logins (including failures) and elevations;
  - user, TOTP, device and setting changes;
  - SSH keys, Linux users and file operations;
  - backups, restores, updates and reboots;
  - CLI actions (actor `cli(root)`).
- **Tamper-evident:** every row stores the SHA-256 of the previous row's hash plus its own fields.
  - `GET /api/audit/verify`, the GUI chip and `tapkvm-server admin audit verify` recompute the chain.
  - Startup verifies it and logs an error if it is broken.
- **Retention:** one year. Pruning stores an anchor hash, so the remaining chain still verifies.
- **Exports:** CSV from the GUI (with the chain status in the header). Backups include the audit table.

## Least privilege

- The web/API process runs as `tapkvm` (a system account with no password and no login shell, D85) under systemd hardening:
  - `ProtectSystem=strict`, `NoNewPrivileges`;
  - only `CAP_NET_BIND_SERVICE`.
- Root actions go through `tapkvm-netd` on a socket only group `tapkvm` can open, with a fixed request vocabulary: each request is one named operation with checked arguments, never a command line.
  - **What that does and doesn't protect:** the split keeps bugs in the web process from running as root by accident, and keeps root code small. It is not a wall against a fully taken-over web process: three requests are root-equivalent by design, namely the file manager (whole filesystem, D24), Linux users and SSH keys, and the web terminal (a shell as the configured account, D66). The helper trusts the server for *when* to run them; the server's permission, elevation and audit rules are what guard them.
  - The helper keeps its own audit line for every shell it starts (`terminal.shell`, actor `system`), so a shell the server didn't record would still show.
- The admin CLI socket accepts only **root** (or the server's own user), checked with SO_PEERCRED.
- **SSH changes are validated:**
  - `sshd -t` runs before reloading, and a rejected config is reverted;
  - password login can't be turned off until at least one account has a key;
  - existing SSH sessions survive reloads.
- **File manager:**
  - absolute paths only, no `..`;
  - core system directories (`/`, `/etc`, `/usr`, …) can't be deleted or renamed;
  - uploads are atomic (temp file, then rename);
  - TapKVM's own data is out of reach (D81): the data folder (accounts, authenticator secrets, audit trail, TLS keys), `/etc/tapkvm`, the hotspot password and the first-run credentials file can't be listed, read, changed, moved or deleted, also not through a symlink; folders that hold them are archived without them. Enforced in the root helper.
- **Restore archives** may only contain the known backup paths.
- **Remote keyboard/mouse (D44):** off by default; turning it on or changing it needs elevation. Only admin connections may control, one at a time, and every take, take-over and release is audited (single keystrokes are not logged, so typed passwords for the source don't end up in the audit trail). The server writes HID reports only to the two gadget devices or, with an external adapter (D72), to the serial port chosen for it, which the root helper grants; netd creates the gadget from a fixed configfs layout (no paths from the request). Keys are released on release, disconnect, focus loss and after 10 min idle, so a dropped connection can't leave a key held down on the source.

## Integrity and availability

- The DB is flushed with read-back hash verification and keeps one previous generation (D31).
- Updates (D89) are signed packages: Ed25519 signature checked against `/etc/tapkvm/update-keys/` before anything is read, every file's SHA-256, no path that leaves its folder, no setuid bits, CPU type and version checked. The previous release and a database copy are kept, and a failed update goes back by itself. Going back (or restoring a backup) carries later audit entries over, so the audit trail keeps every entry. Release folders and update logs are out of the file manager's reach, and `--reset` removes them.
- **Updates from GitHub releases (D133)** go through the same checks: GitHub is only the transport, never trusted for the contents. The repository setting accepts only `owner/name`; downloads come only from `https://github.com/<repo>/releases/download/`, HTTPS only (redirects too), size-limited, in the root helper; an ARMv6 board never takes an ARMv7 package. Installing needs `system.manage` with elevation (or the off-by-default automatic install) and is audited (`update.github`). Every update check's finding is audited when it changes (`update.check`). For viewers (1.0.15): the version each viewer account reports, once per change (`update.viewer_version`, "updated from x.y.z"), each download of a viewer build from the box (`update.viewer_download`) and each viewer build the box fetched from the release (`update.viewer_fetch`).
- **Restore takes only encrypted, authenticated backups (D133);** plain `.tar.gz` archives are refused before anything is unpacked.
- **Version changes from outside the admin page** (installer, packages) are audited at start (`version.installed`).
- Scheduled device restarts are off by default and audited (`system.reboot`).
- **Save before a restart (D142):** *Reboot device*, *Restart service* and the restart jobs first write the request to the audit trail and save the database and event log; when that save fails they refuse and say why (from the page an admin may accept restarting unsaved, asked each time). Stopped by systemd for any other reason, the server records `server.stop` and saves again.
- Supervisors restart capture, audio and Wi-Fi on failure, and log every recovery step.

## Outgoing data (all optional; off by default except the update check of a build that names its repository, D138)

| Feature | Where it goes | Protection |
|---|---|---|
| Alerts (G8) | Webhook / ntfy / SMTP chosen by an **elevated** admin | Sent with `curl`; secrets in a 0600 config file in RAM (never on the command line); SMTP over `smtp://` requires STARTTLS (`ssl-reqd`); SMTP password never returned by the API or written to the audit log |
| Syslog (G18) | UDP to a host chosen by an elevated admin | Plain UDP: use it only on a trusted LAN/VPN |
| Metrics (G14) | Pulled by your Prometheus | Bearer token (hash stored, shown once) or an admin session |
| Scheduled backups (G9) | A directory on the Pi (USB recommended) | Archives contain secrets (password hashes, TLS key, Wi-Fi PSKs); written as root with mode 0600 |
| Recordings (G13) | USB drive or RAM folder | Admin-only download/delete; contain whatever the HDMI source shows |
| Update check (D133, D138) | `api.github.com` and GitHub's release downloads: daily when the build names its repository (`PROJECT_REPO` / `TAPKVM_REPO`, D138) or an admin set one; installing by itself stays off. Turn it off with the repository `off` or the job "Look for updates on GitHub" | HTTPS only; nothing about the device is sent beyond the request itself (user agent `tapkvm/<version>`) |

**Home Assistant (D43), both off by default:**

| Part | Exposure | Protection |
|---|---|---|
| RTSP camera (port 8554) | Home network / VPN addresses only unless an elevated admin allows public ones; max 4 connections | **Home Assistant logins** (stream-only, not TapKVM users, created by an elevated admin, password shown once, only the Digest hash stored); Digest MD5 (password never sent); stateless 5-min nonces; per-IP lockout after 20 wrong logins / 10 min; revoking ends live streams. RTP itself is **unencrypted**: anyone on the LAN path can watch a running stream. UDP mode sends only to the address of the signed-in RTSP connection (`destination=` ignored), so it can't be used to aim traffic at a third party. The QR code shown at login creation contains the password: treat it like one |
| MQTT status card | Outgoing to the broker an elevated admin sets | Broker user/password (write-only in the API, `***` in the audit log). Plain TCP: use it on the home network. Commands (recording, HDMI rescan) only with "Allow control"; audited as `homeassistant`, refusals too. Anyone who can publish to the broker can use the controls — limit the broker's users |

Home Assistant itself has no per-camera permissions: every HA account sees the camera.

**Own TLS certificate (G10):** an elevated admin can install a certificate + key (validated; the key must match). The self-signed pair is kept for one-click revert. Apps pin fingerprints, so they must trust the server again after a change.

**Client updates (G12):** clients download new builds only from the server they already pin, with their device token, and verify size + SHA-256 announced by that same server before swapping the binary. Trust therefore equals trust in the server's admin (who publishes the builds) — there is no separate code-signing key.

## Permissions, separation of duties and the access matrix (D49, D60)

- Eight built-in groups; only Administrator both manages users and changes security or system settings; the Auditor only reads. Pinned by tests in `perm.rs`.
- **No privilege escalation:** nobody can grant a permission they don't hold, or act on an account that holds permissions they don't (access, password, disable, delete, pairing code, devices, sessions).
- A password change ends the account's other admin-page sessions (an admin's reset ends all of them).
- [ACCESS.md](ACCESS.md) is generated from the source: every route and the permission that guards it. Tests fail on a route without a check, a changing route without an audit entry, or a stale ACCESS.md.

## Secrets at rest, required authenticators, password rules (D135)

- **Authenticator (TOTP) secrets** are stored encrypted (AES-256-GCM, a fresh nonce each time, the account id as associated data so a value can't be moved to another account). The key is `secrets.key` in the data folder (0600, the `tapkvm` account), or sealed in the TPM (below). Databases from before 1.0.12 are encrypted at the first start (`security.secrets_encrypted` in the audit trail). A database file on its own (a stray copy, a snapshot) no longer reveals them; the encrypted backup carries the key so a restore keeps working.
- **Required authenticator** (`auth.require_totp`, Settings → Security → Sign-in rules, security.manage + elevation, audited as `auth.rules`): accounts holding any permission that needs elevation can still sign in and elevate with the password, but that elevation only unlocks setting up their own authenticator; every serious action answers `totp_enrol_required`, also for a session elevated before the rule was turned on, and turning an authenticator off is refused. Nobody is locked out: setting one up stays possible, recovery codes work, root can reset (`admin totp reset`). **Every other way in follows the same rule (D137):** Remote Desktop and VNC refuse such an account at sign-in (`rdp.login`/`vnc.login` "refused: authenticator required"), the app's sign-in and pairing refuse to issue it a device token (`totp_enrol_required`, audited as `login.device`/`pair`), a viewer connection already open loses remote control within 5 s of the rule being turned on (it can still watch), and an open Remote Desktop or VNC session ends at its next check. Not affected: accounts that can only watch (they hold no permission that needs elevation), the root console (`tapkvm-server admin …` is root on the device), and the camera stream for Home Assistant (RTSP and the snapshot URL), which signs in with its own watch-only machine login, not a person's account; that login is listed as an accepted risk under "Plain-text transports".
- **Passwords** (`auth.password_min_length`, 8–64, 8 by default; a security check asks for 12): never a common or board-default password, never containing the user name, never one repeated character or a straight run; the same rules for the admin page, the API and the root command line. Refusals are audited (without the password).

## Hardware trust: TPM and hardware clock (D135)

Found at every start, on any board, OS or CPU; nothing is configured, and a device without either runs in software mode without a warning.

**TPM 2.0 or later** (`/sys/class/tpm/tpm*/tpm_version_major` ≥ 2, `/dev/tpmrm0`; the `tapkvm` account must be able to open it: the installer and package upgrades create group `tss` when missing, add the account, and install `60-tapkvm-tpm.rules` so the device belongs to `tss`, D140):

| Situation | What happens |
|---|---|
| Never had a TPM | Software mode: `secrets.key` (0600). No warning. |
| A TPM is present | The key is sealed in it (an ECC P-256 storage key derived from the owner seed each time, nothing persistent in the TPM; the sealed object is `fixedTPM`, `fixedParent`, `noDA`), mixed with the TPM's random generator when new, checked by unsealing once, and only then is `secrets.key` deleted. `tpm-bound.json` records the manufacturer, version, device and a fingerprint of the storage key. Audit: `security.tpm_bound`. |
| Present but can't be opened | Software mode with a note (health: warn; security check `device_key`: warn, with the fix). |
| Bound, and the TPM is removed, swapped, cleared, refuses to unseal or can't be opened | **Fail closed**: the key stays locked; there is no fall-back to a software key or plain text, and no new key is made. Audit `security.tpm_mismatch` (failed); a red banner on the dashboard, health `tpm` fail, security check `device_key` fail, and every use of a secret answers with the reason and the recovery. Authenticator codes can't be checked while it lasts; recovery codes (stored as hashes) still sign in (below). |

| The binding record (`tpm-bound.json`) is damaged, or deleted while the sealed key (`secrets.key.tpm`) is still there | **Fail closed** the same way (D140): no new key, and the sealed key and the record are left untouched for recovery. |

**Only the service binds (D140).** The key is sealed, re-sealed or unbound only by `tapkvm-server serve`. A command run as root (`admin …`, `init`, `backup`) can open a TPM the service account can't; it uses a key that is already sealed but never seals one, so the service is never locked out of a TPM it can't open. Each TPM command is given up after 20 s, so a TPM that stops answering can't hang the start.

**Anti-cloning:** a copy of the SD card or disk (database, sealed key and marker) is useless on other hardware, and on this one after the TPM was cleared.

**Recovery**, any of: put the original TPM back (or undo the clear); restore an encrypted backup (the root helper unseals the key into the encrypted archive, so a restore seals it to the TPM present then, audited `security.tpm_rebound`, or unbinds openly on hardware without one, `security.tpm_unbound`); or a **factory reset**: `sudo systemctl stop tapkvm-server && sudo tapkvm-server factory-reset --yes && sudo tapkvm-server init`. That deletes the database, the keys and both hardware bindings (backups stay); after it a device without a TPM simply starts in software mode. The TPM binding can't be "forgotten" on its own: the secrets are sealed by it. Before a factory reset deletes anything it writes a last audit entry (`system.factory_reset`), saves the whole trail with its chain check to `factory-reset-<time>.audit.jsonl` in the data folder (kept by the reset), and sends that entry to the off-box collector when one is set, waiting up to 15 s (D140).

### Locked device key and required authenticators

With "require an authenticator" on and the device key locked, administrators can't use their authenticator codes: the secrets they'd be checked against are encrypted with the locked key. Sign-in answers `503 device_key_locked` with these steps, and the sign-in form asks for a **recovery code** instead, which is checked against its hash and still works (once each). Signed in, fix the cause from Status, or from the root command line: (1) put the original TPM back or undo the clear in the firmware settings; (2) restore an encrypted backup (System → Storage & backup → Backups, signed in with a recovery code); (3) factory reset as above (root command line). Without recovery codes only (1) and (3) remain: keep recovery codes somewhere safe. A secret that is damaged rather than locked gets `503 totp_unreadable` and the same recovery-code way in.

**Battery-backed hardware clock** (`/sys/class/rtc/rtc*`: Pi 5, PCs, I2C modules such as DS3231/PCF8523 once their overlay is loaded): the first clock seen with a sane time is bound (`rtc-bound.json`, audit `hardware.rtc_bound`). While it is healthy and NTP can't be reached, the time counts as trusted (TOTP codes, certificate dates, audit timestamps, D40); with NTP the root helper writes the time back to it when it drifts 2 s or more (`RTC_SET_TIME`). A bound clock that disappears, can't be read (oscillator stopped) or lost its time (flat battery) is a problem on the dashboard, in health (`rtc`), the security checks and the audit trail (`hardware.rtc_problem`), checked every 15 minutes, never a crash. Fix: reconnect or replace it (or its battery); removed on purpose: `sudo tapkvm-server hardware forget rtc`, or a factory reset. Not yet run on a board with such a clock (none of the test devices has one).

**Crypto instructions:** AES and SHA instructions (AES-NI, ARMv8 Crypto) are reported on the page; the AES-GCM, ChaCha20 and SHA code picks them at run time and uses a constant-time software path without them.

## Risks an admin may accept (D142)

Some actions that can do harm ask first instead of being refused: the server answers `409 risk_required` with the reason, the page shows it with an **I understand the risk** box, and only a confirmed resend goes ahead. Every acceptance is audited (`risk.accepted`).

| Asked | Remembered |
|---|---|
| Recordings in a folder on a system disk that is an SD card, eMMC or of unknown kind (flash wear) | per folder, until reset |
| Recordings in memory above 100 MB | until reset |
| Updating a package-managed install from the admin page | until reset |
| Video above the board's known limit | until reset |
| Restarting without a successful save, installing an older version, a weak password, alerts, syslog or audit forwarding to an unencrypted destination | asked every time |

Remembered answers are listed under Settings → Security → *Accepted risks*; **Reset** makes one ask again (`settings.manage` with elevation, audited `risk.reset`). Guards that protect the device itself stay hard refusals with no box to tick: password length 8–128, the SSH and sudo lock-out guards, the last admin and system accounts, protected kernel modules, plain video outside the local network, the web terminal as root, TapKVM's sealed paths, the virtual-media free-space guard, a restore from a newer version and the WPA password lengths.

## Plain-text transports: accepted risks (D135)

Every one is **off by default**, turned on only by an elevated admin with `security.manage`, audited, and shown by the security checks while on. Nothing that signs in or controls the device ever crosses them in plain text unless listed.

| Transport | What crosses in plain text | Why accepted | Compensating controls |
|---|---|---|---|
| Unencrypted LAN video (D62, `stream.plain_lan`) | The picture and sound | Boards too slow to encrypt video | Local-network addresses only; view-only; single-use tokens fetched over HTTPS; sign-in, tokens, REST and remote control stay on TLS; failed security check while on |
| RTSP camera for Home Assistant (D43, `ha.rtsp_enabled`) | The picture and sound (RTSP/RTP has no TLS in Home Assistant) | Home Assistant's camera integration | Digest sign-in with stream-only Home Assistant logins (not TapKVM accounts, password shown once, hash stored); home network / VPN addresses only unless `ha.rtsp_allow_public`; at most 4 connections; per-address limits |
| MQTT status card (D43) | Status values, and commands when "Allow control" is on; broker user and password | Most home brokers have no TLS | Outgoing only, to the broker the admin sets; commands only with "Allow control" (a security check warns): recording, HDMI rescan and, when power control is wired, wake and the power button; every command audited |
| Syslog forwarding (G18, `syslog.target`) | Log lines (no passwords, tokens or secrets are logged) | Standard UDP syslog | Elevated admin only; the security check names it; use a trusted LAN or VPN |

## Optional unencrypted LAN video (D62)

Off by default. When an admin turns it on, apps on the local network receive video and audio without encryption on a separate port; sign-in, tokens, REST and remote control stay on TLS, and plain connections are view-only and use single-use tokens that HTTPS refuses. The Security checks page shows a failed check while it's on. When someone takes control in the app while on the plain link, the app reconnects over TLS for that session first (D133).

## Remote Desktop (D65)

Off by default; turning it on needs `security.manage` and elevation and is audited. TLS only (same certificate and cipher order as the admin page). Sign-in uses the admin page's rules: per-address and per-user rate limits, the same password check, and the authenticator code (typed after the password) for accounts that have one, so RDP is not a way around MFA. Access needs the `rdp.connect` permission; control also needs `kvm.control`. Rechecked every 5 s; the session also ends at `session.max_hours`. Every sign-in, refusal and end is audited (`rdp.login`, `rdp.end`). It listens on `server.bind` and answers **home-network and VPN addresses only** (same rule as RTSP), so a mistaken port forward doesn't expose it. A connection that hasn't signed in within 30 s is dropped and counted as a failed attempt (there is one RDP slot; nobody can hold it without signing in). Every rejected sign-in takes the same slow password check, so timing doesn't show which accounts have an authenticator. RDP-only accounts can't open the admin page. Clients warn "no NLA": NLA would need Windows-style CredSSP; TLS mode with TapKVM's own checks was chosen instead.

**Apps without H.264 (D127):** if a Remote Desktop app never turns on H.264 graphics, or stops acknowledging the H.264 picture for 3 s, that connection gets still pictures instead: the box decodes each keyframe and sends it through the classic bitmap path. The switch is logged and audited (`rdp.stills`). Sign-in, permissions and limits are unchanged.

## VNC (D128)

Off by default; turning it on needs `security.manage` and elevation and is audited (`vnc.settings`). The only security type offered is **VeNCrypt X509Plain**: TLS first (same certificate and cipher order as the admin page), then a TapKVM username and password inside it. **The classic VNC password and unencrypted sessions are not offered at all**: one shared password of at most 8 characters under a broken cipher is not a sign-in TapKVM accepts, so apps that only know it can't connect. Sign-in uses the admin page's rules, exactly as Remote Desktop does: per-address and per-user rate limits, the slow password check on every rejection, the authenticator code typed after the password. Access needs `vnc.connect`; control also needs `kvm.control`. Rechecked every 5 s; ends at `session.max_hours`. Sign-ins, refusals and ends are audited (`vnc.login`, `vnc.end`). Home-network and VPN addresses only; at most 3 connections; a connection that hasn't signed in within 30 s is dropped and counted as a failed attempt. Clipboard text from the app is read and discarded. An app that lists the Open H.264 encoding gets the encoder's stream unchanged; any other app gets still pictures (keyframes decoded on the box, changed tiles only).

**No signal (D129):** while the source sends nothing, Remote Desktop and VNC sessions are shown a fixed notice picture made on the box. It carries no data from the device.

## Web terminal (D66)

Off by default; turning it on needs `security.manage` and elevation and is audited, and on the CLI `terminal.enabled` is root-only. The shell is started by the root helper as the configured Linux account; the server itself never gains root. System accounts, accounts without a login shell, accounts that don't exist and expired accounts are refused (the first three already when the setting is saved). `root` is allowed if the owner chooses it; an account with passwordless sudo is root in practice. Opening needs `terminal.use` (Administrator, System administrator) and an elevated session; the WebSocket takes a single-use 60 s token that is tied to the admin-page session and refused by the video stream. The terminal ends with that session, when you press **Lock**, after 15 minutes idle, at `session.max_hours`, or when the permission or the switch goes. Elevation simply running out does not end an open shell (that would cut a package upgrade in half); the idle limit covers a forgotten one. At most two terminals are open at once. A wrong, expired or reused token is audited and counts against the sign-in rate limit. Audited: open, close, duration, byte counts; keystrokes are deliberately not recorded (passwords). The terminal library (xterm.js) is served from the device, pinned and hash-checked (`web/lib/xterm/README.md`).

## Web terminal for several accounts (D120)

The terminal can be on for up to 8 Linux accounts. Each one is checked against root's on-device policy (D113) when it is saved and again when a terminal opens; a terminal never opens as an account that is not on, and a refused attempt is in the audit trail. The security check reports the riskiest account (root, or passwordless sudo).

## Security tools from the installer (D121)

The installer installs fail2ban, needrestart, apt-listbugs and libpam-tmpdir once per device from the OS's own package list, through the same audited Fix path as the page (`tools.enable` in the audit trail). `--no-security-tools` declines; the decision is remembered, and removing a tool on the page is not undone by a later update.

## Hardware inventory (D122)

System → Hardware and `GET /api/system/hardware` are read-only and need no root helper. Hardware (MAC) addresses, Bluetooth addresses and serial numbers identify the device, so they are returned only with `network.manage` or `system.manage`; everyone else gets the rest. The downloaded JSON holds exactly what the page shows to that person, and the download is audited (`hardware.download`). Memory modules and a PC's serial number come from the root helper, which only reads the SMBIOS table. The job *Watch for hardware changes* audits each part that appears or goes (`hardware.added`, `hardware.removed`, CC6.4 and CC7.1 evidence) and warns, which reaches alerts; the recorded words hold no address or serial number.

## Crawlers, AI agents, archives and scanners (D63)

Every response carries `X-Robots-Tag: noindex, nofollow, noarchive, nosnippet, noimageindex, notranslate, noai, noimageai` and `tdm-reservation: 1`; `robots.txt` and `ai.txt` disallow everything; known AI crawlers, Common Crawl, web archives, search engines and self-identifying scanners get 403 on every listener. This only stops software that identifies itself: Shodan and similar scanners use generic agents. **Don't expose TapKVM to the internet**; use it on your LAN or over a VPN.

## What the Security checks page covers (D53)

**Firewall (D84):** off by default; while on, an nftables table of TapKVM's own (iptables where the kernel has no nftables) drops everything except replies, loopback, ICMP, DHCP, mDNS, SSH, the admin page, the features that are enabled and the owner's rules. Rule text is built only from typed or filtered values and reaches the tool on standard input. Changes need elevation, are audited, and are undone by the root helper unless confirmed within 60 s.

**Installer and the distribution's firewall (D134):** when firewalld or ufw runs, the installer opens only the admin page's port (and the plain-HTTP redirect, and mDNS); everything else stays with the Security checks page's *Fix* (G10). Install choices are kept in `/etc/tapkvm/install.env`, which is read as data and never executed. Boards get the hardware watchdog (availability). The default-password check knows the images of every board with a profile (DietPi, FriendlyElec, BeagleBoard, Pine64, StarFive, Milk-V, NVIDIA). Updates are refused on package-managed installs, must match the CPU exactly, run one at a time, and a failed GitHub release is never retried automatically. Reading the GPIO lines for the wiring form and the LED test needs the security permission; saving the wiring stays elevated and audited.

Every check is mapped to SOC 2 Trust Services Criteria and says what was found and what to do (the list is `compliance.rs`; which lines appear depends on what the device has and what is switched on): authenticators for everyone with admin-page access; SSH passwords and root login; passwordless sudo; development build; stream encryption and unencrypted LAN video; RTSP reachability; hotspot password; firewall; certificate; audit chain; alerts; clock; system log; Lynis score; automatic updates (apt, dnf; none on pacman); scheduled backups and whether the last one worked; database saves; Wi-Fi radio; **Remote Desktop on; web terminal on, and as whom; unencrypted links (MQTT, syslog); session, idle and elevation limits at their maximum; number of accounts that can change security or users.** Added since: default and initial passwords, guessable administrator names and the first-run credentials file; the serial console, virtual media and Home Assistant control when on; a second firewall manager; an OS without a profile; disk health; whether a restore was ever tested; a restart waiting for a new kernel; services still running replaced libraries (needrestart); fail2ban, apt-listbugs and libpam-tmpdir (D119); and the web terminal judged by the riskiest of its accounts (D120). The page is evidence for an audit, not a certification.

## Accepted dependency advisories

`cargo deny` (part of `scripts/check.sh`) fails on any known security advisory
unless it is listed in `deny.toml` with a reason and a review date. Accepting
one is a decision made by the owner, recorded here and in the commit that
adds it. Current exceptions, all accepted on 2026-12-11 and due for review in
2027-03:

| Advisory | Crate | Comes in through | Why it doesn't affect TapKVM |
|---|---|---|---|
| RUSTSEC-2023-0071 | `rsa` 0.10.0-rc (Marvin timing attack) | RDP server only: ironrdp → picky | TapKVM's RDP server accepts TLS only (`with_tls`, no NLA/CredSSP, no legacy RDP security). Its certificate is ECDSA P-256 (`tls.rs`), so no RSA private-key operation ever runs, and there is nothing to time. |
| RUSTSEC-2026-0620 | `curve25519-dalek` 5.0.0-rc (wrong results with the AVX-512 backend) | RDP server only: ironrdp → picky → ed25519-dalek | The AVX-512 backend is only built with an explicit `curve25519_dalek_backend` cfg or AVX-512 `target-cpu`/`target-feature` flags; TapKVM's builds set neither. The bug can't occur on ARM or RISC-V at all, and Ed25519 isn't used by TLS-only RDP. |

**When to look again:** when `cargo update` brings a picky release built on a
fixed `rsa`/`curve25519-dalek`, remove the entries from `deny.toml` and this
table. If anyone adds NLA or RSA certificates to the RDP server, the first
exception no longer holds: remove it and fix the dependency first. Building
without RDP (`--no-default-features`) leaves both crates out.

## Known limitations
- **Update signing key:** whoever holds the private key (`~/.config/tapkvm/release-key.pk8` on the machine that makes releases) can make packages every device accepts. Keep it offline and backed up. Changing it means shipping the new public key in a package signed with the old one.
- **The root helper's sandbox is thin (D87, D135):** `tapkvm-netd` runs as root with only the systemd restrictions none of its jobs needs (personality, realtime, cgroups, socket families, obsolete system calls, a few unused capabilities: `systemd-analyze security` 9.6 → 9.0 on the Pi Zero W). Its jobs write `/etc`, `/boot` and `/usr`, reload drivers, set the clock and mount disks, and the web terminal's root shell is its child and inherits every restriction, so the stronger switches stay off; the unit file lists each one and why. Earlier text: Its request set is fixed and validated, but systemd hardening directives are still to be added and tested on a device.
- **Backups (D107, D133):** every backup is a `.tapkvmbak` file encrypted with AES-256-GCM (1 MiB authenticated chunks); its data key is wrapped by this device's key and, once set, by the recovery passphrase. Restore accepts only these files. Without a recovery passphrase a backup opens only on the device that made it (a security check says so); keep the passphrase somewhere safe, apart from the backups.
- **Old images, `preflight --fix` only (D87):** package lists past their validity date are accepted (signatures still checked), and a clock that is years off is first set from a plain-HTTP time. Someone on the network path during that install could serve old but genuinely signed lists.
- **Holding sign-in slots (D87):** one address can occupy Remote Desktop's single pre-sign-in slot, and a few addresses the camera stream's. Both are off by default and local-network only.
- **Test client command line (D87, D144):** the client people use has no command line since 1.0.15: the password is typed in its window only. The never-released `tapkvm-test-client add --password` (tests only) is visible to other accounts on that computer while it runs.
- **Hotspot password in the process list:** the same as the next item, when the setup hotspot is created or its password is changed.
- **RDP without NLA (D65):** TapKVM checks the password itself inside TLS; clients show a warning. Local and VPN addresses only.
- **Plain-text integrations on the LAN:** RTSP (Digest sign-in, unencrypted video), MQTT, remote syslog, and the optional unencrypted video port (D62). Each is off by default.
- **File manager and the audit data (D81):** the file manager can't reach TapKVM's own data, so managing files doesn't give access to password hashes, authenticator secrets or the audit database. Not covered: the web terminal, which is a real shell with its own permission and its own failed security check while it can become root.
- **File manager and links swapped in a race (D137):** the file manager checks a path (links followed) against TapKVM's own data, then acts on it by name. Someone with a shell on the device could replace a file in a folder they can write to (such as `/tmp`) with a link to TapKVM's data between the check and an admin's download or move. This needs local shell access, exact timing and an admin acting on that file at that moment; an admin can make a backup of the data anyway. Backups in the backup list are opened without following links (D137).
- **Wi-Fi password in the process list (N2, D81):** passwords for joining a network and for the hotspot go to NetworkManager in a root-only file, not on `nmcli`'s command line. If NetworkManager refuses the file, the helper falls back to the command line and logs a warning saying so. WEP and enterprise networks still use nmcli's own command. Not yet confirmed on a device.

## Web hardening

- Strict CSP: `default-src 'self'` (no inline scripts, no `eval`, no CDN), `frame-ancestors 'none'`, `nosniff`, `no-referrer`.
- All GUI text is escaped; no framework (D25).
- The plain-HTTP port only redirects. It serves the unauthenticated Wi-Fi setup page **only to clients of the WPA2-protected setup hotspot**.

## Operator checklist

1. The setup hotspot has no default password (D141): a password chosen at install (`deploy-pi.sh` asks for it; it is never printed or put on a command line) or else a random 16-character one made for the device and shown once in the installer's summary (root-only in `/etc/tapkvm/hotspot.psk`); updates keep it. Devices still on the password published before 1.0.13 fail the security check "Setup hotspot has its own password" until it is changed (Settings → Network → Setup hotspot, or the check's Fix).
2. Sign in, then **set up TOTP** (Settings → Security → Security).
3. Add your SSH key (System → Linux users & SSH) and turn password SSH login off.
4. Keep `/root/tapkvm-admin-credentials.txt` safe or delete it after storing the password elsewhere.
5. Download a backup after the setup is complete; keep it off the device, or schedule backups to a USB drive (System → Storage & backup → Backups → Schedule).
6. Note the 10 TOTP **recovery codes** somewhere safe.
7. Optional: set an alert destination (Settings → Integrations → Alerts & log forwarding) and send a test alert.
8. Expose TapKVM only on the LAN or a VPN. Never port-forward it to the internet.
