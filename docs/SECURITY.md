# TapKVM security

Controls follow the *spirit* of SOC 2 Type II (D33). **TapKVM is not certified.**

## Secure defaults (D142)

What a fresh install does before anyone changes a setting. Tests check
everything here. The setting names are those of `tapkvm-server admin config`.

| Area | Default |
|---|---|
| Admin page | HTTPS only on port 443. Port 80 only redirects (and serves the setup page to hotspot clients). The device makes its own self-signed certificate, and apps pin its fingerprint (D41) |
| First account | `init` makes the admin with a random password. It prints the password once and saves it root-only. There is no default password anywhere. `init` also runs at each update. While somebody can manage users, it changes no account. An account is made an administrator again only when nobody can manage users, and the audit trail has it (`user.role`) |
| Setup hotspot | A random 16-character password per device unless one is chosen at install (D141) |
| Sign-in | In 10 minutes, 20 failures per address lock that address, and 10 failures per account lock that account. Sign-ins from an address that the account used before (the exact address) are exempt from the account lock. Passwords have at least 8 characters and are checked against common ones (`auth.password_min_length`, D135) |
| Sessions | 12 hours at most, signed out after 30 minutes idle, elevated mode 20 minutes (`session.*`). Every serious change needs elevation |
| Second factor | Available to every account that can open the admin page. `auth.require_totp` makes it a must for accounts that can elevate (off by default so the first sign-in works) |
| Secrets at rest | A device key encrypts authenticator secrets and other credentials in the database (bound to a TPM when one is present, D135). Backups are encrypted (D107) |
| Off until turned on | Remote keyboard/mouse (`kvm.enabled`), serial console, web terminal, Home Assistant camera and MQTT, remote access through the tunnel (`tunnel.enabled`), unencrypted LAN video (`stream.plain_lan`, which also fails a security check) |
| Network reach | The RTSP camera answers only home-network and VPN addresses (D43) |
| Outgoing connections | Time servers (D40), the package sources of the system (a daily check) and the update check of a build that names its repository (D138). Alerts, log forwarding, Home Assistant and remote access connect only when set up |
| Updates | Only packages signed with a trusted key. On .deb/.rpm installs, the admin page asks an admin to accept a risk before it installs an update (D134, D142) |
| Audit trail | On for everything serious, hash-chained, kept a year (D33) |
| Protections of the system | On a new device, the kernel protections and the block of unused network protocols are on. `--no-security-tools` leaves them out (D271) |
| Root work | Only in the root helper, reachable by root and the service account (D85) |
| Production builds | No fault-injection or plain-HTTP switches (`dev-tools`, D142). Capture helpers cannot write core dumps (D136) |

## System hardening (D102)

Security checks offers fixes for the Lynis findings that suit an appliance. DECISIONS.md D102 gives the list, what each fix writes, and what is left alone on purpose (USB storage, IP forwarding, password ageing). TapKVM checks applied items again daily and puts them back if they change. Every re-apply is in the audit trail.

Four of those come with their own page (D119):

- fail2ban: Security checks → Fail2ban (bans, unban, limits)
- needrestart: System → Restarts
- apt-listbugs: on the Packages card
- libpam-tmpdir: on the Web terminal card.

The code handles the conflicts between them:

- needrestart never restarts TapKVM or the network stack.
- Package runs that TapKVM starts never stop for needrestart or apt-listbugs questions.
- fail2ban never bans the device itself and keeps its own firewall table.
- When you remove a tool on its page, the daily job does not install it again.

## Threat model in one paragraph

- TapKVM runs on a LAN, or behind a router-level VPN such as Tailscale (D26). The apps can also reach it through the optional Cloudflare tunnel (D159).
- An **admin login is root on the Pi** (D23/D24): the GUI manages SSH keys, Linux users, files and updates. Protect admin accounts accordingly.
- Viewers can only watch, and only through the native apps (D27).
- An app sign-in cannot call the admin API, except `/api/admin-page`. There, it can open the admin page or change its internet switch (D185). Over its stream connection, it may do these actions with the matching permission (D125):
  - control the source (`kvm.control`)
  - wake the source or press its power button (`power.control`)
  - change the mouse type while it holds control
  - choose the quality level (`settings.manage`).

  None of these actions is possible on the unencrypted video link. All of them are audited.
- All traffic is TLS with a self-signed certificate that clients **pin** (D4). An attacker on the network cannot read or change streams or passwords. After a client pins the certificate, the attacker also cannot impersonate the server. TLS 1.3 and 1.2 only (rustls with `ring`). On CPUs without AES hardware, the server prefers ChaCha20-Poly1305, which is equally strong and 15× faster there (D59).
- **Certificate warnings (D41):** first contact and any later change show a warning with the fingerprint(s) and **Accept** / **Reject**. Nothing is accepted silently. A changed certificate stops the stream until the user decides (non-interactive runs refuse, and `--fingerprint` accepts only an exact match).
- The first contact (trust on first use) is the moment to compare fingerprints.

## Accounts and sign-in

- **Passwords:** argon2id (8 MiB, t=2, tuned for the Pi Zero W), checked in constant time. Unknown usernames take the same time as wrong passwords.
- **Rate limiting:** 20 failures per IP and 10 per username within 10 minutes → `429`. A separate limit is **5 wrong authenticator/recovery codes per user per 10 minutes** (sign-in, elevation, turning TOTP off). A correct password does not reset this limit. The per-username and authenticator limits are separate for the tunnel and the private network (D175). Every failure is audited, except the repeats after a lock.
- **TOTP (D29):**
  - optional for each admin
  - RFC 6238 (SHA-1, 30 s, 6 digits, ±1 step)
  - a code cannot be used twice
  - required at sign-in after it is enabled
  - turning it off needs an elevated session *and* a valid code.
- **Recovery codes (G3):** enabling TOTP issues 10 one-time codes (`xxxxx-xxxxx`, ~49 bits each). Only SHA-256 hashes are stored. A code works anywhere a TOTP code does (sign-in, elevation, turning TOTP off) and is audited (`totp.recovery_code`). A warning is logged when ≤ 2 are left. A new set needs elevation. The codes are deleted with TOTP.
- **Lost authenticator:** use a recovery code, or over SSH run `sudo tapkvm-server admin totp reset <user>`. **Lost TOTP and lost SSH access = locked out** (by design). Recovery is re-flashing, or restoring a backup that has a known admin.
- **Elevation (D30):** serious actions need a fresh TOTP code, or the password for admins without TOTP. That unlocks a **20-minute** elevated session (adjustable 5–60 min, D56). Each elevated change starts that time again, and reading does not. "Lock" ends it early. Setting up the authenticator needs it too (otherwise an unlocked browser could enrol the attacker's phone). Covered actions:
  - SSH and Linux users
  - files and backups
  - restore, update, reboot
  - admin-account changes and turning TOTP off.
- **Sessions:**
  - web: 12 h maximum and a **30 min idle timeout** (both adjustable within 1–24 h and 5–120 min, D56). Input on the preview (from the connection that has control), in the web terminal and in the serial console is activity. Watching, output and automatic messages are not. The maximum stays. The cookie is `HttpOnly; Secure; SameSite=Strict`, and every state-changing request also carries a CSRF token.
  - app device tokens: 90 days by default (adjustable 1–365 days, Settings → Security → Sign-in sessions → *App sign-ins last*, D115). They are revocable per device.
  - web sessions live only in RAM.
- **Pairing codes:** 6 digits, 10 minutes, single use, in RAM only. After 50 wrong codes in 10 minutes from all addresses together, every open code is cancelled. Wrong codes through the tunnel do not count here (they have their own limit). The open codes of an account end when its password or access changes (D175). A code for someone else who can use the admin page needs `users.manage` and elevation.
- **Permissions (D49):** 25 permissions in 8 built-in groups (Viewer, Operator, Auditor, Security officer, User manager, System administrator, App operator, Administrator) plus custom ones. TapKVM reads them on every request, so changes apply at once. **App tokens can watch**, and do only the app actions in the threat model above. The rest of the admin API needs a signed-in web session. Live video, the browser preview, remote control and the live log check the sign-in again every 5–10 s. They end when the sign-in ends or the permission is removed.
- **One-time sign-in link (D50, D188):** `sudo tapkvm-server admin login-code USER`, in each build. Root only, one use, 10 minutes, audited. The link signs in with elevation, so give it to nobody.
- **Root's commands (D188):** each command that changes the box needs root. A refusal is audited (`cli.refused`). An entry of a command has the actor `cli(root, NAME)`, where NAME is the account that used `sudo`. A person with full root rights can change that name.
- **The lock of the admin page over the internet (D188):** `admin tunnel page-off` writes `/etc/tapkvm/admin-page.lock`. While the file is there, the page stays closed over the internet, whatever the setting says. The file manager and a restore cannot change it. A root terminal can.
- **The local port of the admin page (D185):** the app opens it on `127.0.0.1`, and only a browser with its cookie can use it. A browser sends a cookie to all ports of an address. On Windows and macOS, another user of the same computer could thus receive it. On Linux, the app refuses connections of other users. Use the page only on a computer whose users you trust.
- **Session review (G4):** Settings → Security → *Signed-in sessions* lists web sessions (IP, browser, idle time) and app sign-ins. You can sign out any one, or "everywhere else". To sign out another user who can manage users, you need elevation. A signed-out app is disconnected immediately. Session IDs shown are hash prefixes, and tokens are never exposed.
- **Clock (G2):** TOTP, certificate validity and audit times need a correct clock. The dashboard warns while the kernel says NTP is not synchronised or the time is implausible. TOTP errors mention it.
- **Clock correction (D40):**
  - Only netd (root) sets the clock, and never while NTP is synchronised.
  - HTTPS time needs ≥ 2 agreeing sources (without a certificate check, they move the clock only forward).
  - An admin's browser time is used only after a correct password, only for admin web sign-ins, and only while the server clock is untrusted.
  - Automatic corrections only move the clock **forward**, never below the last trusted time. They move it by at most ~a year, unless a TOTP code checked at the browser's time vouches for the time.
  - A TOTP code valid at the server's own time proves the server clock, and then the browser is ignored.
  - Backward or larger moves need the elevated button.
  - While the clock is untrusted, nothing is pruned by age (sessions, logs, audit).
  - A backward correction clamps stored TOTP steps. TOTP is then checked at the browser's time with the normal ±1 step window and replay protection.
  - All corrections are audited (`clock.set`).

## Remote access through the tunnel (D159, D174, D176)

- **Only the apps' API.** Through the Cloudflare tunnel the box serves only `GET /api/info`, `POST /api/login` (an app sign-in with `device`), `POST /api/pair`, `GET /api/stream` (app tokens only), `GET /api/client/update`, `GET /api/client/download/{platform}`, `GET` and `POST /api/admin-page`, and `POST /api/admin-page/open`. All other paths answer 404. The box removes cookies from requests through the tunnel, so a sign-in of the admin page cannot be used or made there. The one exception is below.
- **The admin page, off by default (D185).** The switch is *Admin page over the internet*. While it is on, the tunnel also serves the admin page, only to sessions from `POST /api/admin-page/open`. From the internet, only an account with *security.manage* can open one. The box checks this for each request. The apps read and change the switch at `/api/admin-page`. Such a session needs three things: an app that is signed in with admin-page access, the switch, and the check of Elevate. The check is the authenticator code, or the password of an account without an authenticator. Wrong answers count toward the limits of a sign-in. Serious actions need Elevate again.
- **The page on the device of the app.** The app serves the page on a port of `127.0.0.1`. Other programs on the device can connect to that port, so it trusts none of them. The link works one time in 60 seconds. The browser gets a cookie for that port only, and never the session of the box. A request with another `Host` or `Origin` is refused.
- **A page ends with its app.** The switch, a removed app, a new password and the idle limit end the page. They also end its open connections. A page that was opened at home does not work through the tunnel.
- **Cloudflare sees no secrets.** The apps put the box's own TLS inside the tunnel's WebSocket, with the box's certificate pinned. Cloudflare sees only encrypted bytes. It can stop the tunnel, but it cannot read a password, a token or a pairing code, or take the place of the box.
- **New boxes only with a pairing code.** Over the internet an app adds a box only from its pairing code (D176). The code holds the certificate fingerprint from the box's own screen. The apps never take a first certificate through the tunnel.
- **Limits.** The tunnel has one budget for all addresses together: 100 wrong sign-ins and 30 wrong pairing codes in 10 minutes. After that, sign-ins or pairing through the tunnel wait. The locks of one account are also separate: 10 wrong sign-ins or 5 wrong authenticator codes through the tunnel lock it only there. The private network is not affected. The limits for one address count an IPv6 address by its /64.
- **Turn it off from the shell.** `sudo tapkvm-server admin tunnel off` stops the tunnel and deletes its token (root only, audited). `admin tunnel status` shows its state. "Off" always means that cloudflared stopped and that the token is deleted. In each other case the answer is an error, and remote access stays on.
- **The token leaves with the data.** A reset, a factory reset, `uninstall.sh --purge` and `apt purge` delete the token of the tunnel. A removal that keeps the data also keeps the token and says so ([REMOTE-ACCESS.md](REMOTE-ACCESS.md)).
- **Audit.** Each audit entry made through the tunnel has the real address (from `CF-Connecting-IP`), and its target ends in "(through the tunnel)".

## Audit trail (D33)

- **Recorded for every security-relevant action:** time, actor, source IP, action, target and result. That includes:
  - logins (including failures) and elevations
  - user, TOTP, device and setting changes
  - SSH keys, Linux users and file operations
  - backups, restores, updates and reboots
  - refused attempts to get more rights, to change an account or a group with more permissions, or to sign it out. Also changes that would lock out the user managers. The same attempt makes one entry in a time window
  - CLI actions (actor `cli(root)`, or `cli(root, NAME)` with sudo), also the refused ones
- **Tamper-evident:** every row stores the SHA-256 of the previous row's hash plus its own fields.
  - `GET /api/audit/verify`, the GUI chip and `tapkvm-server admin audit verify` recompute the chain.
  - Startup verifies it and logs an error if it is broken.
- **Retention:** one year. Pruning deletes only from the start of the chain and stores an anchor hash, so the remaining chain still verifies. Pruning runs at most once a day, so an entry can stay one day longer. Each time it leaves one entry `audit.pruned` with the count, the numbers and the times of the deleted entries. A database copy from another device (restore) keeps all entries of this device.
- **After a restore:** the restored database is older. At the next start, the server adds each later entry of the replaced database again, marked `[from before the restore, <time>]`. The entry `db.restored` gives their number.
- **Exports:** CSV from the GUI (with the chain status in the header). Backups include the audit table.

## Least privilege

- The web/API process runs as `tapkvm` (a system account with no password and no login shell, D85) under systemd hardening:
  - `ProtectSystem=strict`, `NoNewPrivileges`
  - only `CAP_NET_BIND_SERVICE`.
- Root actions go through `tapkvm-netd` on a socket that only group `tapkvm` can open. It has a fixed request vocabulary: each request is one named operation with checked arguments, never a command line.
  - **Limits of the split:** it keeps bugs in the web process from running as root by accident, and keeps root code small. It is not a wall against a web process that an attacker fully controls. Three requests are root-equivalent by design. These are the file manager (whole filesystem, D24), Linux users and SSH keys, and the web terminal (a shell as the configured account, D66). The helper trusts the server for *when* to run them. The permission, elevation and audit rules of the server are what guard them.
  - The helper keeps its own audit line for every shell it starts (`terminal.shell`, actor `system`). Thus a shell that the server did not record still shows.
  - **Restore is root-equivalent too.** A restore writes files as root, so the helper limits what a backup can change (1.2.0 audit):
    - The `[terminal]` table of `/etc/tapkvm/config.toml` stays as it is on this device (D113). A backup cannot turn the web terminal on or add root.
    - The update keys in `/etc/tapkvm/update-keys/` are never restored. Only the installer writes them.
    - The admin page over the internet stays closed after a restore, unless it was open before. The lock of root is never in a backup (D188).
    - If you keep the accounts of this device, their permission groups and the key of their authenticators stay too (D188).
    - The SSH drop-in (`10-tapkvm.conf`) keeps only `PasswordAuthentication`, `KbdInteractiveAuthentication` and `PermitRootLogin` with their known values. The helper removes all other lines.
  - **Files the server gives the helper** (database snapshots, the event log for diagnostics) are opened once, without following a link. The helper refuses a file with more than one name (a hard link). It reads the open file, never the path again. Thus the server cannot change the path between the check and the read.
  - **Virtual media:** the helper opens the image inside the media folder without following a link, with the rights of the service account. It refuses a file with a second name and a file in a folder of the system. It gives the drive the open file (`/proc/self/fd/N`), not the name. The kernel keeps its own reference to that file.
  - **cloudflared reaches Cloudflare and nothing else (D196).** The kernel refuses it each address that is not a tunnel server or resolver of Cloudflare. This includes SSH on a public address of the box. `scripts/test-tunnel-unit.sh` checks it. The tunnel checks the block before each start and does not start without it (D270).
  - **cloudflared never runs as root.** The helper starts it as `tapkvm-tunnel`, also to read its version. It has no other groups, no new privileges and no capabilities (`setpriv`). The helper never replaces cloudflared with an older version.
  - **Downgrades from the admin page stop at a floor** (`DOWNGRADE_FLOOR` in the helper binary, now 1.2.0). The server can ask for a downgrade, but the helper refuses a version below the floor. Only root can go lower: `sudo tapkvm-server admin update apply --allow-downgrade`. *Go back* has the same floor, and root uses `sudo tapkvm-server admin update rollback`.
  - **System updates need `system.manage` and elevation (D197).** This applies to the schedule, *Run now*, the restart and the choice of restart. The right to postpone a restart is `kvm.control` or `system.manage`. The server reads it again for each request. The unencrypted link cannot postpone. On the command line, `admin updates` changes something only for root. `?display=1` on the stream only says that nobody operates the screen, and gives no rights.
  - **System updates have no input (D197).** The server can only start a run and read its state and log. The steps, the options and the packages to leave out are fixed in the helper. The log hides lines with a password and the sign-in data in repository addresses. The helper keeps its own audit line for each run (`system.updates_run`, actor `system`).
  - **Terminal groups:** the helper finds the groups of the account before it starts the shell. Between fork and exec, the child only calls `setgroups`, `setgid` and `setuid`.
- The admin CLI socket accepts only **root** (or the server's own user), checked with SO_PEERCRED.
- **SSH changes are checked:**
  - `sshd -t` runs before reloading, and a rejected config is reverted
  - password login cannot be turned off until at least one account has a key
  - existing SSH sessions survive reloads.
- **File manager:**
  - absolute paths only, no `..`
  - core system directories (`/`, `/etc`, `/usr`, …) cannot be deleted or renamed
  - uploads are atomic (temp file, then rename)
  - TapKVM's own data is out of reach (D81). This is the data folder (accounts, authenticator secrets, audit trail, TLS keys), `/etc/tapkvm`, the Cloudflare tunnel token (`/etc/tapkvm-tunnel`), the hotspot password and the first-run credentials file. They cannot be listed, read, changed, moved or deleted, also not through a symlink. Folders that hold them are archived without them. The root helper enforces this.
- **Restore archives** may only contain the known backup paths. Some of these paths are not installed: see "Restore is root-equivalent too" above.
- **Remote keyboard/mouse (D44):** off by default. Turning it on or changing it needs elevation. Only connections with `kvm.control` may control, one at a time. Every take, take-over and release is audited (not single keystrokes, so typed passwords for the source are not in the audit trail). The server writes HID reports only to the two gadget devices. With an external adapter (D72), it writes them to the serial port chosen for it, which the root helper grants. The gadget is created by netd from a fixed configfs layout (no paths from the request). Keys are released on release, disconnect, focus loss and after 10 min idle. Thus a dropped connection cannot leave a key held down on the source.
- **Firmware of the Pico (D248):** the HDMI source has the USB port of the Pico. Thus the Pico takes no command for an update, a reset or BOOTSEL from USB. A starter program that no update can change runs only firmware with the signature of the release, for its chip, and not an older version. The firmware comes from the server package, or from the newest release in the repository of the server updates (D275). Nobody can give a file or an address. Before TapKVM sends a downloaded file, it checks the signed list of checksums, the chip, the version, and the signature of the firmware. An update needs `security.manage` and a confirmed session, and leaves `kvm.firmware_update` in the audit trail. The command that opens the USB drive needs a new random value, which the box reads from its own USB port. A person who can press the BOOTSEL button can always load another program.

## Integrity and availability

- The DB is flushed with read-back hash verification and keeps one previous generation (D31). A start with the older save, with an empty database or with another certificate is audited and shown in the bell (D222).
- Updates (D89) are signed packages. TapKVM checks:
  - the Ed25519 signature against `/etc/tapkvm/update-keys/`, before anything is read. The installer makes this folder hold exactly the keys that the release ships. It removes a key that the release does not ship.
  - the SHA-256 of every file
  - no path that leaves its folder
  - no setuid bits
  - CPU type and version.

  The previous release and a database copy with its checksum are kept, and a failed update goes back by itself. A damaged copy is never put back, because TapKVM would then start with an empty database. Going back (or restoring a backup) carries later audit entries over, so the audit trail keeps every entry. Release folders and update logs are out of reach of the file manager, and `--reset` removes them.
- **Updates from GitHub releases (D133)** go through the same checks. GitHub is only the transport, never trusted for the contents. The repository setting accepts only `owner/name`. Downloads come only from `https://github.com/<repo>/releases/download/`, HTTPS only (redirects too), size-limited, in the root helper. Installing needs `system.manage` with elevation (or the automatic installation, D199) and is audited (`update.github`). The finding of every update check is audited when it changes (`update.check`). For viewers (1.0.15), these are audited:
  - the version each viewer account reports, once per change (`update.viewer_version`, "updated from x.y.z")
  - each download of a viewer build from the box (`update.viewer_download`)
  - each viewer build that the box fetched from the release (`update.viewer_fetch`).
- **Restore takes only encrypted, authenticated backups (D133).** Plain `.tar.gz` archives are refused before anything is unpacked.
- **Version changes from outside the admin page** (installer, packages) are audited at start (`version.installed`).
- Scheduled device restarts are off by default and audited (`system.reboot`).
- **Save before a restart (D142):** *Reboot device*, *Restart service* and the restart jobs first write the request to the audit trail. Then they save the database and event log. When that save fails, they refuse and say why. From the page, an admin may accept a restart without a save (asked each time). If systemd stops the server for any other reason, the server records `server.stop` and saves again.
- Supervisors restart capture, audio and Wi-Fi on failure, and log every recovery step.

## Data that leaves the device (all optional, off by default except the time sync and the update check)

| Feature | Where it goes | Protection |
|---|---|---|
| Alerts (G8) | Webhook / ntfy / SMTP chosen by an **elevated** admin | Sent with `curl`. Secrets are in a 0600 config file in RAM (never on the command line). SMTP over `smtp://` needs STARTTLS (`ssl-reqd`). The SMTP password is never returned by the API or written to the audit log. The audit trail and the log show only the scheme, host and port of an address, because its path can hold a key |
| Syslog (G18) | UDP to a host chosen by an elevated admin | Plain UDP: use it only on a trusted LAN/VPN |
| Audit copy (D114) | A syslog server (`udp://`, `tcp://`, `tls://`) or an `https://` webhook set by an elevated admin with `security.manage` | TLS with `tls://` and `https://`. An unencrypted destination asks first (`forward.cleartext`). Of a webhook, the audit trail shows only the host |
| Remote access (D159) | Cloudflare, for apps away from the network | Cloudflare carries only encrypted bytes. See "Remote access through the tunnel" above |
| Time sync (D40) | NTP servers, and HTTPS time sources while NTP does not work | Only time requests. *HTTPS time* can be turned off |
| Metrics (G14) | Pulled by your Prometheus | Bearer token (hash stored, shown once) or an admin session |
| Scheduled backups (G9) | A directory on the Pi (USB recommended) | Backups contain secrets (password hashes, TLS key, Wi-Fi PSKs). They are encrypted (D107) and written as root with mode 0600 |
| Recordings (G13) | USB drive or RAM folder | Admin-only download/delete. They contain whatever the HDMI source shows |
| Update check (D133, D138) | `api.github.com` and GitHub's release downloads: daily when the build names its repository (`PROJECT_REPO` / `TAPKVM_REPO`, D138) or an admin set one. A newer signed release installs by itself at night (D199, on by default). On an install from a .deb or .rpm, the package of the version that runs is downloaded after each update (D224). Turn off the check with the repository `off` or the job "Look for updates on GitHub" | HTTPS only. Nothing about the device is sent beyond the request itself (user agent `tapkvm/<version>`) |

**Home Assistant (D43), both off by default:**

| Part | Exposure | Protection |
|---|---|---|
| RTSP camera (port 8554) | Home network / VPN addresses only unless an elevated admin allows public ones. Max 4 signed-in connections | **Home Assistant logins** (stream-only, not TapKVM users, created by an elevated admin, password shown once, only the Digest hash stored). Digest MD5 (password never sent). Stateless 5-min nonces. Per-IP lockout after 20 wrong logins / 10 min (an IPv6 address counts by its /64). Revoking ends live streams. RTP itself is **unencrypted**: anyone on the LAN path can watch a running stream. UDP mode sends only to the address of the signed-in RTSP connection (`destination=` ignored). Thus it cannot be used to aim traffic at a third party. The QR code shown at login creation contains the password: treat it like one |
| MQTT status card | Outgoing to the broker an elevated admin sets | Broker user/password (write-only in the API, `***` in the audit log). Plain TCP: use it on the home network. Commands (recording, HDMI rescan, wake, the power button) only with "Allow control". They are audited as `homeassistant`, and refusals once in 10 minutes. Anyone who can publish to the broker can use the controls: limit the broker's users |

Home Assistant itself has no per-camera permissions: every HA account sees the camera.

**Own TLS certificate (G10):** an elevated admin can install a certificate + key (validated, and the key must match). The self-signed pair is kept for one-click revert. Apps pin fingerprints, so they must trust the server again after a change.

**Client updates (G12, D170, D171):** the apps get releases from GitHub. They check each file against the checksum list of the release, which a release key built into the app must have signed. The desktop client installs such a release by itself by default, on a Mac as a whole app from the disk image (D198). The Android app gives it to the installer of Android.

**The app for iPhone and iPad (D231):** it uses the engine of the Android app, with the same check of the certificate. The tokens are in a file with AES-256-GCM encryption. The key is in the Keychain, only for this device. The app can add to Photos and cannot read them. iOS asks for the local network after the page that gives the reason.

**Permissions of the Android app (D228):** the app asks for notifications and to install its own updates. It asks for the camera when the scanner opens, and for *Nearby devices* on Android 17. It has no access to the photos, videos or files of the phone. It only adds its own snapshots and recordings. Other apps that may read the photos and videos of the phone can also read those.

**Start after boot and kiosk mode (D232):** both are off until you turn them on. *Start after boot* needs *Display over other apps*. TapKVM uses it only to open its window after a boot, and draws nothing over other apps. Other apps cannot send the message that starts it.

In kiosk mode, TapKVM is the Home app. This is not a lock: a person at the tablet can open the settings of Android and other apps. A tablet without a screen lock shows the default box to each person near it. Sign it in with an account that can only do what the tablet needs.

**Diagnostics of a device (D259, D263):** an app or the preview tells the box what its device is only if the person there allows it. Each box has its own switch. It is off by default, and its text lists what goes out and how long the box keeps it. An admin with `users.view` sees the details after a confirmation (elevated mode), and each look is audited (`viewer.details`, `device.reports`). The audit entry has no part of the details.

The box keeps the last 10 connections of a device for 30 days at most, in its database. They go with the device and with its account. When the person turns the switch off, the box deletes them and records it (`device.reports_deleted`). A backup that was made before still has them. They have no picture, no address and no keystrokes. The details of apps of 1.7.1 and of the preview stay only in memory.

**Stream reports (D262):** with the same consent, the app sends numbers about its stream after six seconds and then each ten. The box takes one each 8 seconds at most and keeps 60. It refuses values that cannot be, and more data than it sent to this viewer. No stream, level or permission depends on them. They go only over encrypted connections, also through remote access.

**Restart of the box from the apps (D198):** *Postpone* goes only over TLS. The box checks the right again for each request (D197).

**Update service of the client packages (D198):** a .deb or .rpm of the desktop client has a root service, `tapkvm-client-update`, for updates without a password. A user can only ask, and the service trusts nothing from a user:
- **The wish** is to open the pipe `/run/tapkvm-client/ask`. The service never reads the pipe, and a pipe keeps nothing. Its folder is of root, so nobody can replace the pipe with a link.
- **The download** runs as `nobody`, in a child process. Only this child talks to the network. Root gets three blocks of bytes from it, each with a size limit.
- **The check** is by root, in memory. A release key built into the client must have signed the checksum list. The list must name a higher version of the installed package, so an old signed release is refused. Then root writes the package into `/var/lib/tapkvm-client-update`, which only root can open, and checks the name, version and architecture inside.
- **The install** is an upgrade only, and removes no package. A stop of the service waits for its end. After a power cut, a mark in the folder starts a repair at the next start of the computer.
- **Many wishes** start the service at most once a minute.
- **The unit** has few capabilities, no home folders and no devices. A package manager writes to the whole system, so `ProtectSystem=` and `NoNewPrivileges=` are not possible.
- **An admin** can turn it off: `sudo systemctl disable --now tapkvm-client-update.path`. It stays off after an upgrade.

What stays: somebody who controls the network can hide a new release, but cannot give a false one.

The desktop client can also get a build from the box that it already pins, with its device token. It checks the size and SHA-256 that this same box gives. Such a build has no signature that the client can check, so the trust is in the admin of the box. Thus the client installs it only after a click and a confirmation.

## Permissions, separation of duties and the access matrix (D49, D60)

- Eight built-in groups. Only Administrator both manages users and changes security or system settings. The Auditor only reads. Tests in `perm.rs` pin this.
- **No privilege escalation:** nobody can grant a permission that they do not hold. Nobody can act on an account that holds permissions that they do not hold (access, password, disable, delete, pairing code, devices, sessions).
- A password change ends the account's other admin-page sessions (an admin's reset ends all of them).
- [ACCESS.md](ACCESS.md) is generated from the source: every route and the permission that guards it. Tests fail on a route without a check, a changing route without an audit entry, or a stale ACCESS.md.

## Secrets at rest, required authenticators, password rules (D135)

- **Authenticator (TOTP) secrets** are stored encrypted with AES-256-GCM and a fresh nonce each time. The account id is the associated data, so a value cannot be moved to another account. The key is `secrets.key` in the data folder (0600, the `tapkvm` account), or sealed in the TPM (below). Databases from before 1.0.12 are encrypted at the first start (`security.secrets_encrypted` in the audit trail). A database file on its own (a stray copy, a snapshot) no longer reveals them. The encrypted backup carries the key, so a restore keeps working.
- **Required authenticator** (`auth.require_totp`, Settings → Security → Sign-in rules, security.manage + elevation, audited as `auth.rules`):
  - Accounts that hold any permission that needs elevation can still sign in and elevate with the password. But that elevation only unlocks the setup of their own authenticator.
  - Every serious action answers `totp_enrol_required`, also for a session elevated before the rule was turned on. Turning an authenticator off is refused.
  - Nobody is locked out: setting one up stays possible, recovery codes work, and root can reset (`admin totp reset`).
  - **Every other way in follows the same rule (D137):**
    - The sign-in and pairing of the app refuse to issue it a device token (`totp_enrol_required`, audited as `login.device`/`pair`).
    - A viewer connection already open loses remote control within 5 s after the rule is turned on (it can still watch).
  - Not affected:
    - accounts that can only watch (they hold no permission that needs elevation)
    - the root console (`tapkvm-server admin …` is root on the device)
    - the camera stream for Home Assistant (RTSP and the snapshot URL). It signs in with its own watch-only machine login, not the account of a person. That login is listed as an accepted risk under "Plain-text transports".
- **Passwords** (`auth.password_min_length`, 8–64, 8 by default, a security check asks for 12): the length limits always apply. A weak password is a common or board-default one, one with the user name, one repeated character or a straight run. The admin page and the API ask before they take a weak password (`password.weak`, D142). The root command line refuses it.

## Hardware trust: TPM and hardware clock (D135)

TapKVM finds these at every start, on any board, OS or CPU. Nothing is configured. A device without either runs in software mode without a warning.

**TPM 2.0 or later** (`/sys/class/tpm/tpm*/tpm_version_major` ≥ 2, `/dev/tpmrm0`). The `tapkvm` account must be able to open it. The installer and package upgrades create group `tss` when missing and add the account. They also install `60-tapkvm-tpm.rules`, so that the device belongs to `tss` (D140).

| Situation | What happens |
|---|---|
| Never had a TPM | Software mode: `secrets.key` (0600). No warning. |
| A TPM is present | The key is sealed in it (an ECC P-256 storage key derived from the owner seed each time, nothing persistent in the TPM. The sealed object is `fixedTPM`, `fixedParent`, `noDA`). When new, the key is mixed with the random generator of the TPM. TapKVM checks it by unsealing once, and only then deletes `secrets.key`. `tpm-bound.json` records the manufacturer, version, device and a fingerprint of the storage key. Audit: `security.tpm_bound`. |
| Present but cannot be opened | Software mode with a note (health: warn, security check `device_key`: warn, with the fix). |
| Bound, and the TPM is removed, swapped, cleared, refuses to unseal or cannot be opened | **Fail closed**: the key stays locked. There is no fall-back to a software key or plain text, and no new key is made. Audit `security.tpm_mismatch` (failed). A red banner shows on the dashboard, health `tpm` fails and security check `device_key` fails. Every use of a secret answers with the reason and the recovery. Authenticator codes cannot be checked while it lasts. Recovery codes (stored as hashes) still sign in (below). |
| The binding record (`tpm-bound.json`) is damaged, or deleted while the sealed key (`secrets.key.tpm`) is still there | **Fail closed** the same way (D140): no new key, and the sealed key and the record are left untouched for recovery. |

**Only the service binds (D140).** The key is sealed, re-sealed or unbound only by `tapkvm-server serve`. A command run as root (`admin …`, `init`, `backup`) can open a TPM that the service account cannot open. Such a command uses a key that is already sealed, but never seals one. Thus the service is never locked out of a TPM that it cannot open. Each TPM command is given up after 20 s, so a TPM that stops answering cannot hang the start.

**Anti-cloning:** a copy of the SD card or disk (database, sealed key and marker) is useless on other hardware. It is also useless on this hardware after the TPM was cleared.

**Recovery** is one of these:

- Put the original TPM back (or undo the clear).
- Restore an encrypted backup. The root helper unseals the key into the encrypted archive. Thus a restore seals the key to the TPM present at that time (audited `security.tpm_rebound`). On hardware without a TPM, the restore unbinds openly (`security.tpm_unbound`).
- Do a **factory reset**: `sudo systemctl stop tapkvm-server && sudo tapkvm-server factory-reset --yes && sudo tapkvm-server init`. This deletes the database, the keys, the TLS certificate, both hardware bindings and the token of the tunnel for remote access (backups stay). The certificate is new after it, so each app and browser shows a warning once: compare the fingerprint, then accept it. After it, a device without a TPM starts in software mode.

The TPM binding cannot be "forgotten" on its own, because the secrets are sealed by it. Before a factory reset deletes anything, it does these steps (D140):

- It writes a last audit entry (`system.factory_reset`).
- It saves the whole trail with its chain check to `factory-reset-<time>.audit.jsonl` in the data folder (kept by the reset).
- It sends that entry to the off-box collector when one is set, and waits up to 15 s.

### Locked device key and required authenticators

With "Authenticator needed" on and the device key locked, administrators cannot use their authenticator codes. The secrets that the codes are checked against are encrypted with the locked key. Sign-in answers `503 device_key_locked` with these steps. The sign-in form then asks for a **recovery code** instead, which is checked against its hash and still works (once each). After sign-in, fix the cause from Status, or from the root command line:

1. Put the original TPM back, or undo the clear in the firmware settings.
2. Restore an encrypted backup (System → Storage & backup → Backups, signed in with a recovery code).
3. Do a factory reset as above (root command line).

Without recovery codes, only (1) and (3) remain: keep recovery codes somewhere safe. A secret that is damaged rather than locked gets `503 totp_unreadable` and the same recovery-code way in.

**Battery-backed hardware clock** (`/sys/class/rtc/rtc*`): examples are the Pi 5, PCs, and I2C modules such as DS3231/PCF8523 after their overlay is loaded. TapKVM binds the first clock seen with a sane time (`rtc-bound.json`, audit `hardware.rtc_bound`). While the clock is healthy and NTP cannot be reached, the time counts as trusted (TOTP codes, certificate dates, audit timestamps, D40). With NTP, the root helper writes the time back to the clock when it drifts 2 s or more (`RTC_SET_TIME`).

A bound clock can disappear, fail to be read (oscillator stopped) or lose its time (flat battery). TapKVM then shows a problem on the dashboard, in health (`rtc`), in the security checks and in the audit trail (`hardware.rtc_problem`). It checks every 15 minutes and never crashes. Fix: reconnect or replace the clock (or its battery). If it was removed on purpose, run `sudo tapkvm-server hardware forget rtc` or do a factory reset.

**Crypto instructions:** AES and SHA instructions (AES-NI, ARMv8 Crypto) are reported on the page. The AES-GCM, ChaCha20 and SHA code picks them at run time, and uses a constant-time software path without them.

## Risks an admin may accept (D142)

Some actions that can do harm ask first instead of being refused. The server answers `409 risk_required` with the reason, and the page shows it with an **I understand the risk** box. Only a confirmed resend goes ahead. Every acceptance is audited (`risk.accepted`).

| Asked | Remembered |
|---|---|
| Recordings in a folder on a system disk that is an SD card, eMMC or of unknown kind (flash wear) | per folder, until reset |
| Recordings in memory above 100 MB | until reset |
| Video above the board's known limit | until reset |
| Restarting during system updates, during use or without a save, an older version, a weak password, or alerts, syslog or audit to an unencrypted destination | asked every time |

Remembered answers are listed under Settings → Security → *Accepted risks*. **Reset** makes one ask again (`settings.manage` with elevation, audited `risk.reset`). Guards that protect the device itself stay hard refusals with no box to tick:

- password length 8–128
- the SSH and sudo lock-out guards
- the last admin and system accounts
- protected kernel modules
- plain video outside the local network
- the web terminal without the permission of root, or as root when root did not list it by name (D113)
- TapKVM's sealed paths
- the virtual-media free-space guard
- a restore from a newer version
- the WPA password lengths.

## Plain-text transports: accepted risks (D135)

Every one is **off by default**, turned on only by an elevated admin with `security.manage` (syslog: `settings.manage`), audited, and shown by the security checks while on. Nothing that signs in or controls the device ever crosses them in plain text unless listed.

| Transport | What crosses in plain text | Why accepted | Compensating controls |
|---|---|---|---|
| Unencrypted LAN video (D62, `stream.plain_lan`) | The picture and sound | Boards too slow to encrypt video | Local-network addresses only. View-only. Single-use tokens fetched over HTTPS. Sign-in, tokens, REST and remote control stay on TLS. Failed security check while on |
| RTSP camera for Home Assistant (D43, `ha.rtsp_enabled`) | The picture and sound (RTSP/RTP has no TLS in Home Assistant) | Home Assistant's camera integration | Digest sign-in with stream-only Home Assistant logins (not TapKVM accounts, password shown once, hash stored). Home network / VPN addresses only unless `ha.rtsp_allow_public`. At most 4 signed-in connections. Per-address limits |
| MQTT status card (D43) | Status values, and commands when "Allow control" is on. Broker user and password | Most home brokers have no TLS | Outgoing only, to the broker the admin sets. Commands only with "Allow control" (a security check warns): recording, HDMI rescan and, when power control is wired, wake and the power button. Every command audited |
| Syslog forwarding (G18, `syslog.target`) | Log lines (no passwords, tokens or secrets are logged) | Standard UDP syslog | Elevated admin only. The security check names it. Use a trusted LAN or VPN |

## Optional unencrypted LAN video (D62)

Off by default. When an admin turns it on, apps on the local network receive video and audio without encryption on a separate port. Sign-in, tokens, REST and remote control stay on TLS. Plain connections are view-only and use single-use tokens that HTTPS refuses. The Security checks page shows a failed check while it is on. When someone takes control in the app while on the plain link, the app first reconnects over TLS for that session (D133).

Anyone on the network can forge a message on this link. Thus the app does not believe a refusal or a disconnect there and connects again over TLS. When an admin disconnects such a viewer, the server repeats the disconnect once over TLS (within 10 s).

## Web terminal (D66)

Off by default. First, root must allow it on the device: `sudo tapkvm-server admin terminal allow` (D113). Then turning it on needs `security.manage` and elevation and is audited. On the CLI, `terminal.enabled` is root-only.

The root helper starts the shell as the configured Linux account. The server itself never gains root.

These accounts are refused: system accounts, accounts without a login shell, accounts that do not exist and expired accounts. The first three are refused already when the setting is saved. `root` is allowed only when root lists it by name (`admin terminal allow --user root`). An account with passwordless sudo is root in practice.

Opening needs `terminal.use` (Administrator, System administrator) and an elevated session. The WebSocket takes a single-use 60 s token that is tied to the admin-page session. The video stream refuses that token. The terminal ends with that session, when you press **Lock**, after 15 minutes idle, at `session.max_hours`, or when the permission or the switch goes.

When elevation runs out, an open shell does not end (that would cut a package upgrade in half). The idle limit covers a forgotten shell. At most two terminals are open at once. A wrong, expired or reused token is audited and counts against the sign-in rate limit.

Audited: open, close, duration, byte counts. Keystrokes are deliberately not recorded (passwords). The terminal library (xterm.js) is served from the device. Its version and hash are in `portal/package-lock.json`.

## Web terminal for several accounts (D120)

The terminal can be on for up to 8 Linux accounts. TapKVM checks each one against the on-device policy of root (D113) when it is saved, and again when a terminal opens. A terminal never opens as an account that is not on. A refused attempt is in the audit trail. The security check reports the riskiest account (root, or passwordless sudo).

## Security tools from the installer (D121)

The installer installs fail2ban, needrestart, apt-listbugs and libpam-tmpdir once per device from the package list of the OS. It uses the same audited Fix path as the page (`tools.enable` in the audit trail). `--no-security-tools` declines, and the decision is remembered. A later update does not undo the removal of a tool on the page.

## Hardware inventory (D122)

System → Hardware and `GET /api/system/hardware` are read-only and need no root helper. Hardware (MAC) addresses, Bluetooth addresses and serial numbers identify the device, so they are returned only with `network.manage` or `system.manage`. Everyone else gets the rest. The downloaded JSON holds exactly what the page shows to that person, and the download is audited (`hardware.download`). Memory modules and a PC's serial number come from the root helper, which only reads the SMBIOS table. For the check for a copied disk (D193), the helper gives only a digest of the serial number.

The job *Watch for hardware changes* audits each part that appears or goes (`hardware.added`, `hardware.removed`, CC6.4 and CC7.1 evidence). It also warns, which reaches alerts. The recorded words hold no address or serial number.

## Crawlers, AI agents, archives and scanners (D63)

Every response carries `X-Robots-Tag: noindex, nofollow, noarchive, nosnippet, noimageindex, notranslate, noai, noimageai` and `tdm-reservation: 1`. `robots.txt` and `ai.txt` disallow everything. Known AI crawlers, Common Crawl, web archives, search engines and self-identifying scanners get 403 on every listener. This only stops software that identifies itself: Shodan and similar scanners use generic agents.

**Do not expose TapKVM to the internet.** Use it on your LAN or over a VPN. For the apps, you can also use the tunnel ([REMOTE-ACCESS.md](REMOTE-ACCESS.md)).

## What the Security checks page covers (D53)

**Firewall (D84):** off by default. While it is on, an nftables table of TapKVM's own (iptables where the kernel has no nftables) drops everything except:

- replies, loopback, ICMP, DHCP, mDNS, SSH
- the admin page
- the features that are enabled
- the owner's rules.

Rule text is built only from typed or filtered values and reaches the tool on standard input. Changes need elevation and are audited. The root helper undoes them unless they are confirmed within 60 s.

**Installer and the distribution's firewall (D134):** this applies when firewalld or ufw runs. The installer then opens only the port of the admin page (and the plain-HTTP redirect, and mDNS). Everything else stays with the *Fix* of the Security checks page (G10). Install choices are kept in `/etc/tapkvm/install.env`, which is read as data and never executed. Boards get the hardware watchdog (availability).

**Remote access (D187):** the check fails while *Admin page over the internet* is on and an account with admin-page access has no authenticator. Its *Fix* turns that switch off and ends the open pages. The apps keep their remote access.

The default-password check knows the images of every board with a profile (DietPi, FriendlyElec, BeagleBoard, Pine64, StarFive, Milk-V, NVIDIA). After an update of an install from a .deb or .rpm, root installs the package of the same version (D224). A trusted key must have signed its checksum, and its name, version and CPU must be right. An update package must fit the CPU. Only one update runs at a time. The automatic job never tries a failed GitHub release again.

Reading the GPIO lines for the wiring form and the LED test needs the security permission. Saving the wiring stays elevated and audited.

Every check is mapped to SOC 2 Trust Services Criteria and says what was found and what to do. The list is `compliance.rs`. Which lines appear depends on what the device has and what is switched on. The checks are:

- authenticators for everyone with admin-page access
- SSH passwords and root login
- passwordless sudo
- development build
- stream encryption and unencrypted LAN video
- RTSP reachability
- hotspot password
- firewall
- certificate
- audit chain
- alerts
- clock
- system log
- Lynis score
- automatic updates (apt, dnf, none on pacman)
- scheduled backups and whether the last one worked
- database saves
- Wi-Fi radio
- **web terminal on, and as whom**
- **unencrypted links (MQTT, syslog, network shares)**
- **session, idle and elevation limits at their maximum**
- **number of accounts that can change security or users**.

Added since:

- default and initial passwords, guessable administrator names and the first-run credentials file
- the serial console, virtual media and Home Assistant control when on
- a second firewall manager
- an OS without a profile
- disk health
- whether a new device can restore the backups (recovery passphrase)
- the required authenticator, the shortest password, the device key and the hardware clock (D135)
- a restart waiting for a new kernel
- services still running replaced libraries (needrestart)
- fail2ban, apt-listbugs and libpam-tmpdir (D119)
- the web terminal judged by the riskiest of its accounts (D120).

The page is evidence for an audit, not a certification.

## Accepted dependency advisories

`cargo deny` (part of `scripts/check.sh`) fails on any known security advisory
unless it is listed in `deny.toml` with a reason and a review date. Accepting
one is a decision made by the owner, recorded here and in the commit that
adds it.

**Current exceptions: none.** The two accepted on 2026-12-11 were removed in 1.0.15. They were RUSTSEC-2023-0071 (the Marvin timing attack in `rsa` 0.10.0-rc) and RUSTSEC-2026-0620 (the AVX-512 backend of `curve25519-dalek` 5.0.0-rc). Both came only through the Remote Desktop server, which was removed in 1.3.0 (D186). `cargo deny` passes with no exception.

## Known limitations
- **Update signing key:** whoever holds the private key (`~/.config/tapkvm/release-key.pk8` on the machine that makes releases) can make packages every device accepts. Keep it offline and backed up. Changing it means shipping the new public key in a package signed with the old one.
- **The root helper's sandbox is thin (D87, D135):** `tapkvm-netd` runs as root with only the systemd restrictions that none of its jobs needs. These are personality, realtime, cgroups, socket families, obsolete system calls and a few unused capabilities (`systemd-analyze security` 9.6 → 9.0 on the Pi Zero W). Its jobs write `/etc`, `/boot` and `/usr`, reload drivers, set the clock and mount disks. The root shell of the web terminal is its child and inherits every restriction. Thus the stronger switches stay off, and the unit file lists each one and why.
- **Backups (D107, D133):** every backup is a `.tapkvmbak` file encrypted with AES-256-GCM (1 MiB authenticated chunks). Its data key is wrapped by the key of this device and, after it is set, by the recovery passphrase. Restore accepts only these files. Without a recovery passphrase, a backup opens only on the device that made it (a security check says so). Keep the passphrase somewhere safe, apart from the backups.
- **Old images, `preflight --fix` only (D87):** package lists past their validity date are accepted (signatures still checked). A clock that is years off is first set from a plain-HTTP time. Someone on the network path during that install could serve old but genuinely signed lists.
- **Holding sign-in slots (D87):** a few addresses can occupy the slots of the camera stream. It is off by default and local-network only.
- **Test client command line (D87, D144):** the client people use has no command line since 1.0.15: the password is typed in its window only. The never-released `tapkvm-test-client add --password` (tests only) is visible to other accounts on that computer while it runs.
- **Hotspot password in the process list:** the same as the next item, when the setup hotspot is created or its password is changed.
- **Plain-text integrations on the LAN:** RTSP (Digest sign-in, unencrypted video), MQTT, remote syslog, and the optional unencrypted video port (D62). Each is off by default.
- **File manager and the audit data (D81):** the file manager cannot reach TapKVM's own data. Thus file management does not give access to password hashes, authenticator secrets or the audit database. Not covered: the web terminal, which is a real shell with its own permission and its own failed security check while it can become root.
- **File manager and links swapped in a race (D137):** the file manager checks a path (links followed) against TapKVM's own data. Then it acts on the path by name. Someone with a shell on the device could replace a file with a link to TapKVM's data. The file must be in a folder that they can write to (such as `/tmp`). The swap must occur between the check and an admin's download or move. This needs local shell access, exact timing and an admin who acts on that file at that moment. An admin can make a backup of the data anyway. Backups in the backup list are opened without following links (D137).
- **Wi-Fi password in the process list (N2, D81):** passwords to join a network and for the hotspot go to NetworkManager in a root-only file. They are not on the command line of `nmcli`. If NetworkManager refuses the file, the helper falls back to the command line and logs a warning saying so. WEP and enterprise networks still use nmcli's own command.

## Web hardening

- Strict CSP: `default-src 'self'` (no inline scripts, no `eval`, no CDN), `frame-ancestors 'none'`, `nosniff`, `no-referrer`.
- Vue escapes all text on the page. A test forbids `v-html` and each other way to put text into the page as HTML (D225).
- The page has four packages (Vue, Vue Router, xterm.js and its fit add-on). `package-lock.json` has their hashes, and no package runs a program at its installation. The box loads nothing from another server.
- The plain-HTTP port only redirects. It serves the unauthenticated Wi-Fi setup page **only to clients of the WPA2-protected setup hotspot**.

## Operator checklist

1. The setup hotspot has no default password (D141).
   It uses a password chosen at install, or else a random 16-character password made for the device.
   `deploy-pi.sh` asks for the chosen password and never prints it or puts it on a command line.
   The summary of the installer shows the random password once (root-only in `/etc/tapkvm/hotspot.psk`).
   Updates keep the password.
   Devices still on the password published before 1.0.13 fail the security check "Setup hotspot has its own password".
   They fail it until the password is changed (Settings → Network → Setup hotspot, or the Fix of the check).
2. Sign in, then **set up TOTP** (Settings → Security → Security).
3. Add your SSH key (System → Linux users & SSH) and turn password SSH login off.
4. Keep `/root/tapkvm-admin-credentials.txt` safe or delete it after storing the password elsewhere.
5. Download a backup after the setup is complete.
   Keep it off the device, or schedule backups to a USB drive (System → Storage & backup → Backups → Schedule).
6. Note the 10 TOTP **recovery codes** somewhere safe.
7. Optional: set an alert destination (Settings → Integrations → Alerts & log forwarding) and send a test alert.
8. Expose TapKVM only on the LAN or a VPN. Never port-forward it to the internet.
   For apps away from home, you can use the tunnel ([REMOTE-ACCESS.md](REMOTE-ACCESS.md)).
