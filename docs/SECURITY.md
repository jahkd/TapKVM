# TapKVM security

Controls follow the *spirit* of SOC 2 Type II (D33). **TapKVM is not certified.**

## Threat model in one paragraph

- TapKVM runs on a LAN, or behind a router-level VPN such as Tailscale (D26).
- An **admin login is root on the Pi** (D23/D24): the GUI manages SSH keys, Linux users, files and updates. Protect admin accounts accordingly.
- Viewers can only watch, and only through the native apps (D27).
- All traffic is TLS with a self-signed certificate that clients **pin** (D4). An attacker on the network can't read or alter streams or passwords, and can't impersonate the server once a client has pinned it.
- The first contact (trust on first use) is the moment to compare fingerprints.

## Accounts and sign-in

- **Passwords:** argon2id (8 MiB, t=2, tuned for the Pi Zero W), checked in constant time. Unknown usernames take the same time as wrong passwords.
- **Rate limiting:** 20 failures per IP and 10 per username within 10 minutes → `429`. Every failure is audited.
- **TOTP (D29):**
  - optional for each admin;
  - RFC 6238 (SHA-1, 30 s, 6 digits, ±1 step);
  - a code can't be used twice;
  - required at sign-in once enabled;
  - turning it off needs an elevated session *and* a valid code.
- **Lost authenticator:** over SSH, run `sudo tapkvm-server admin totp reset <user>`. **Lost TOTP and lost SSH access = locked out** (by design). Recovery is re-flashing, or restoring a backup that has a known admin.
- **Elevation (D30):** very serious actions need a fresh TOTP code, or the password for admins without TOTP. That unlocks a **20-minute** elevated session; "Lock" ends it early. Covered actions:
  - SSH and Linux users;
  - files and backups;
  - restore, update, reboot;
  - admin-account changes and turning TOTP off.
- **Sessions:**
  - web: 12 h maximum, **30 min idle timeout**, cookie `HttpOnly; Secure; SameSite=Strict`, plus a CSRF token on every state-changing request;
  - app device tokens: 365 days, revocable per device;
  - web sessions live only in RAM.
- **Pairing codes:** 6 digits, 10 minutes, single use, in RAM only.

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

- The web/API process runs as `tapkvm` under systemd hardening:
  - `ProtectSystem=strict`, `NoNewPrivileges`;
  - only `CAP_NET_BIND_SERVICE`.
- Root actions go through `tapkvm-netd` on a socket only group `tapkvm` can open, with a fixed request vocabulary (no shell passthrough).
- The admin CLI socket accepts only **root** (or the server's own user), checked with SO_PEERCRED.
- **SSH changes are validated:**
  - `sshd -t` runs before reloading, and a rejected config is reverted;
  - password login can't be turned off until at least one account has a key;
  - existing SSH sessions survive reloads.
- **File manager:**
  - absolute paths only, no `..`;
  - core system directories (`/`, `/etc`, `/usr`, …) can't be deleted or renamed;
  - uploads are atomic (temp file, then rename).
- **Restore archives** may only contain the known backup paths.

## Integrity and availability

- The DB is flushed with read-back hash verification and keeps one previous generation (D31).
- Server updates are test-run (`--version`); the old binary is kept and restored automatically if the new one isn't healthy within 90 s.
- Supervisors restart capture, audio and Wi-Fi on failure, and log every recovery step.

## Web hardening

- Strict CSP: `default-src 'self'` (no inline scripts, no `eval`, no CDN), `frame-ancestors 'none'`, `nosniff`, `no-referrer`.
- All GUI text is escaped; no framework (D25).
- The plain-HTTP port only redirects. It serves the unauthenticated Wi-Fi setup page **only to clients of the WPA2-protected setup hotspot**.

## Operator checklist

1. Change the hotspot password (Settings → Setup hotspot), or set `HOTSPOT_PASSWORD` before setup.
2. Sign in, then **set up TOTP** (Settings → Security).
3. Add your SSH key (System → SSH keys) and turn password SSH login off.
4. Keep `/root/tapkvm-admin-credentials.txt` safe or delete it after storing the password elsewhere.
5. Download a backup after the setup is complete; keep it off the device.
6. Expose TapKVM only on the LAN or a VPN. Never port-forward it to the internet.
