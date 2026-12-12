# TapKVM: external code and architecture audit (2026-12-12)

An independent, read-only review of the code made before the 1.0.0 release. It is kept here as received, edited for publication only:
- The project's old working name is replaced by **TapKVM**, and file paths, crate names, service names and identifiers are updated to today's names (for example `crates/tapkvm-server`, `/var/lib/tapkvm`, the `tapkvm` service account).
- Tool names and private details (paths on the owner's machine, times) are removed.
- **Line numbers** refer to the tree the review read (commit `40d7f20` before the history was rewritten, D110), so they may have moved.

**What was done about each finding:** [ROADMAP Stage C](ROADMAP.md) lists every item with its outcome; the choices are recorded in [DECISIONS](DECISIONS.md) D106–D113, and the changes in the [CHANGELOG](../CHANGELOG.md) 1.0.0 section.

**Revisions of the review:** Revision 1 was the first audit; Revision 2 re-checked it from a multi-architecture, multi-OS, board-agnostic point of view (§0); Revision 3 replaced single fixes with **options**, backed by research on the existing crates, `DECISIONS.md` and external documentation, without changing findings or severities.

> **How the findings were meant to be used:**
> - The findings are code-verified against the reviewed commit, with file and line citations.
> - The **Solution options** under each finding, and the design forks in §5, are **starting points, not instructions**. Before implementing, research them, benchmark where cost matters (Pi Zero W: 512 MB, single-core ARMv6), and check them against `docs/DECISIONS.md` (especially D31 RAM database, D35 pure-Rust and no-OpenSSL dependencies, D69 boards and OSes as directories, D81 keyfiles, D89 signed updates, D92 restore across versions, D97 storage locations) and the `AGENTS.md` rules (minimal SD writes, never block the video path, docs updated with code).
> - Then **choose deliberately**. Record the choice and the rejected options in a new `DECISIONS.md` entry.
> - The **"Current leaning"** tags are hypotheses to test, not decisions.
- **Method:** read-only. Every claim cites the source at the reviewed commit. Suspicions that couldn't be confirmed in code were dropped or listed in §7.

---

## 0. Revision 2: what changed in the audit of the first audit

**Scope baseline, verified.** Support is not "every Linux". Each OS profile declares `supported` and `init`:
- **Alpine:** `supported = false`, `init = "openrc"` (`distros/alpine/os.toml`).
- **DietPi:** `supported = false`, because its networking is `ifupdown` and TapKVM needs NetworkManager (`distros/dietpi/os.toml`).
- **Supported:** Debian, Ubuntu, Raspberry Pi OS, Armbian, Fedora, Enterprise Linux, openSUSE and Arch. All of them are `init = "systemd"` and `network = "networkmanager"`.

`distros/README.md` ("What TapKVM needs from an OS") requires **systemd and NetworkManager**. So a systemd-based fix is correct on every supported target today. A portable fix must still avoid making an Alpine or OpenRC port harder. Every fix below is written that way.

**Supported architectures, verified** in `scripts/lib/target.sh`. All builds are static musl:

| `uname -m` | Rust target |
|---|---|
| `armv6l` | `arm-unknown-linux-musleabihf` |
| `armv7l` | `armv7-unknown-linux-musleabihf` |
| `aarch64` | `aarch64-unknown-linux-musl` |
| `riscv64` | `riscv64gc-unknown-linux-musl` |
| `x86_64` | `x86_64-unknown-linux-musl` |

**Corrections and nuance added to Revision 1 findings**

| Revision 1 item | What was checked | Result |
|---|---|---|
| SEC-1: proposed `SO_PEERCRED` fix | Does it work on musl and every arch? | **Yes.** tokio 1.54.1 (`Cargo.lock`) provides `UnixStream::peer_cred()` under `cfg(target_os = "linux")` with no libc or arch restriction (`.rust/cargo/registry/src/*/tokio-1.54.1/src/net/unix/ucred.rs:36-42`). That covers all five musl targets. **Nuance added:** the `tapkvm` UID differs per distro and per install, so it must be looked up at runtime from `/etc/passwd`, the same way `chown_group` already looks up the group (`netd/mod.rs:334-347`). Never hard-code it. |
| OS-1: add `-/run/media` to `ReadWritePaths` | Is it systemd-only? | Valid on every supported OS, since all use systemd. **Made portable:** generate the sandbox paths from the configured `data_dir` and `media_dir` at install time, so a future OpenRC service file (`deploy/`) gets the same list. |
| OS-2: diagnostics hard-codes Pi details | Is the runtime also affected? | **Nuance:** the runtime power monitor is already correct. `sysinfo.rs:91` only runs `vcgencmd` when the board profile says `power.monitor == "vcgencmd"`. Only the diagnostics bundle (`netd_admin/backup.rs:312-318`) ignores the board profile. Severity stays Low. |
| BKP-4: back up Linux users and keys "through the existing netd functions" | Do those functions survive a move to another distro? | Partly. `create_linux_user` already picks the sudo group per OS (`netd_compliance.rs:27-30`) and the shell per OS (`netd_admin/users.rs:84-87`). But on distros where `wheel` doesn't grant sudo, the result is wrong: see **new PORT-3**. Restoring admin accounts depends on fixing PORT-3 first. The manifest must also never carry UIDs or GIDs, shell paths, or group names. |
| BKP-5: encrypt backups | Is the format portable across filesystems, low-RAM boards and arches? | Made explicit: the encryption has to live inside the file (FAT, exFAT and NTFS have no POSIX modes; `netd_usb.rs:116`). It should stream so memory stays flat on a 512 MB Pi Zero, be pure Rust (`AGENTS.md` rule 7: no OpenSSL or C dependencies), and be identical on all five targets. |
| BKP-8: restore is board-blind; fix said "restart netd" | Is the fix systemd-only? | Made portable: start, stop and restart go through one service-control helper chosen by the OS profile's `init` field (`distros/*/os.toml`). **Understated in Revision 1:** restored Wi-Fi profiles are tied to one interface name, so a restore onto another board can leave the box offline. Now **PORT-1**. |
| BKP-9: extract with `--no-overwrite-dir` | Does the flag depend on GNU tar? | Yes, it's a GNU tar flag. Backup creation also uses GNU-only `--transform` and `--ignore-failed-read` (`backup.rs:80-81`, `:189-190`). **Portable fix:** extract into a staging folder, then install the known files from Rust with explicit modes. That removes the dependence on which `tar` is installed (now part of PORT-6). |
| Matrix row "Wi-Fi profiles" | Was "reload only" accurate? | It understated the problem: the keyfiles carry `interface-name=` (`netd/nm.rs:116-131`). See PORT-1. |
| Severity of Revision 1 findings | Re-rated with multi-board and multi-OS in mind | No downgrades. BKP-4 and BKP-8 have more impact across boards and are now linked to PORT-1 and PORT-3. |

**New findings in Revision 2:** 7 in total, 3 Medium and 4 Low (§3.5).

---

## 1. Executive summary

| Severity | Revision 1 | Revision 2 (total) |
|---|---|---|
| Critical | 0 | 0 |
| High | 2 | 2 |
| Medium | 5 | **8** |
| Low | 8 | **12** |

**Top findings**
1. **[HIGH] BKP-3:** a restore brings back revoked credentials: users, passwords, TOTP secrets, app/device tokens and sessions.
2. **[HIGH] BKP-4:** backups miss OS state that TapKVM manages: Linux users and sudoers, SSH keys, EDID, virtual media, client builds, hostname, auto-update config.
3. **[MEDIUM] PORT-1 (new):** a restore onto a board with a different Wi-Fi interface name leaves Wi-Fi profiles that can never activate. A headless box can drop off the network.
4. **[MEDIUM] PORT-2 (new):** the client self-update key folds `armv6` and `armv7` into one `"arm"` key and has no `riscv64` key. An ARMv7 build could be served to ARMv6 Pi Zero clients, and RISC-V clients never update.
5. **[MEDIUM] PORT-3 (new):** "sudo" Linux accounts made from the admin page get the `wheel` group on Arch and openSUSE, but nothing makes sure `wheel` can actually use sudo. The page still shows them as sudo users.
6. **[MEDIUM] BKP-1:** root cause of the 4 failing e2e checks. The test uses `/tmp/tapkvm-bk`, which D97 no longer accepts as a backup location.
7. **[MEDIUM] BKP-6:** the root helper's `BackupToDir` skips the `handed_over()` check. **[MEDIUM] SEC-1:** the netd socket has no peer-credential check, no size limit, and no policy checks inside netd.
8. **[MEDIUM] BKP-5:** backups are plaintext and hold every secret, on filesystems without permissions. **[MEDIUM] BKP-8:** restore is fire-and-forget, not atomic, and doesn't check the board.

## 2. Feature inventory and OS integration map

| Feature | Key files | State lives in | OS touchpoints | Board/OS abstraction |
|---|---|---|---|---|
| Capture, encode, recovery, mode picker, EDID | `input.rs`, `pipeline/*`, `v4l2.rs`, `edid.rs`, `quality.rs` | settings `video.*`, `quality.*`, `audio.*`; `<data_dir>/edid.txt` (`input.rs:82`); `config.toml [video] device` (`deploy/config.example.toml:28`) | `gst-launch-1.0`, `/dev/video*`, `v4l2-ctl`, ALSA | Capture backend comes from `board.toml [capture] backend`; detection heuristics in `pipeline/backend.rs:71`, `pipeline/audio.rs:33` |
| Streaming hub, WebSocket, unencrypted LAN stream | `hub.rs`, `stream.rs`, `plain.rs` | settings `stream.*` | TCP ports | portable |
| RTSP, MQTT, Home Assistant | `rtsp.rs`, `mqtt.rs`, `ha*.rs` | settings `ha.*`, table `ha_logins` | TCP/UDP | portable |
| RDP | `rdp.rs`, `third_party/ironrdp-*` | settings `rdp.*` | TCP | portable |
| KVM gadget, adapters, macros, virtual media, serial console | `kvm/*`, `netd_kvm.rs`, `console.rs` | settings `kvm.*`; `<data_dir>/media` | configfs, `/sys/class/udc`, `/dev/hidg*`, serial | `board.toml [usb_gadget]` exists, but `netd_kvm.rs` binds the first UDC it finds (PORT-4) |
| Power monitoring | `sysinfo.rs`, `monitor.rs` | none | `vcgencmd` | gated by `board.toml [power] monitor` (`sysinfo.rs:91`) |
| Auth, sessions, elevation, TOTP, permissions | `auth.rs`, `totp.rs`, `perm.rs`, `sessions_cfg.rs`, `api/*` | tables `users`, `sessions`, `devices`, `recovery_codes` | none | portable |
| Audit, logs, alerts, syslog, metrics | `db/logs.rs`, `alerts.rs`, `syslog.rs` | tables `audit`, `events` | outbound | portable |
| RAM database with verified flush | `db/*` | `<data_dir>/tapkvm.db` | storage | portable; RAM tier from `hwprofile.rs` |
| Backup, restore, scheduled backups, diagnostics | `netd_admin/backup.rs`, `monitor.rs`, `restore_sync.rs` | settings `backup.*` | GNU `tar`, `systemctl`, `nmcli` | hard-codes systemd and GNU tar; diagnostics are Pi-specific (OS-2, PORT-6) |
| Storage locations, USB drives, shares | `storage_locations.rs`, `netd_usb.rs`, `netd_shares.rs` | settings `shares.list`; `/etc/tapkvm/shares` | systemd mount units, `systemctl daemon-reload` (`netd_usb.rs:108`, `netd_shares.rs:56`) | systemd-only |
| Wi-Fi, hotspot, repair, NTP | `netd/{mod,nm,wifi}.rs`, `netd_repair.rs`, `netd_time.rs` | NM keyfiles; `/etc/tapkvm/hotspot.*` | NetworkManager, timesyncd | NM-only; `config.toml network.wifi_iface` (`deploy/config.example.toml:70`) |
| Firewall | `firewall.rs`, `netd_firewall.rs` | settings; `/etc/tapkvm/firewall.json` | nftables or iptables; detects ufw and firewalld (G10) | portable across supported OSes |
| Security checks, Fix buttons, Lynis, hardening | `compliance.rs`, `netd_compliance.rs`, `netd_lynis.rs`, `netd_hardening.rs` | settings `job.*` | `/etc/sysctl.d`, `sshd_config.d`, `modprobe.d`, fail2ban, auditd, apt/dnf auto-updates | package manager reported by the root helper; sudo group via `sudo_group()` (PORT-3) |
| Linux users, SSH, file manager, terminal, modules | `netd_admin/*`, `netd_term.rs`, `modules.rs` | the OS | `useradd`, `usermod`, `chpasswd`, `sshd -t`, `systemctl` | sshd reload is inconsistent (PORT-7) |
| Updates and client updates | `update.rs`, `api/ops.rs:455-571`, `crates/tapkvm-client/src/update.rs` | `/etc/tapkvm/update-keys`; `<data_dir>/clients/<platform>` | binary install | platform key too coarse (PORT-2) |
| Installer and packaging | `scripts/install/*`, `scripts/preflight/*`, `packaging/*`, `deploy/*` | none | apt, dnf/yum, zypper, pacman; systemd units | driven by `distros/*/os.toml` through `tapkvm-server os env` (`distro/mod.rs:156-158`) |

## 3. Findings

Every **Solution option** is written to be board-, OS-, init-system- and arch-agnostic. Board facts belong in `boards/<vendor>/<board>/board.toml`, OS facts in `distros/<id>/os.toml`, and core code reads them (`AGENTS.md`, D69).

### 3.1 Backup, restore and persistence

#### BKP-1 [MEDIUM]: the 4 failing scheduled-backup e2e checks (root cause)
- **Location:** `tests/e2e/e2e.sh:170-175`, `:442`; `api/settings.rs:516-541`; `api/hardware.rs:160-171`; `storage_locations.rs:66-101`; `monitor.rs:98-102`; `tests/ops.rs:145-159`.
- **Mechanism:**
  1. The test schedules backups into `/tmp/tapkvm-bk`.
  2. `backup_schedule` calls `prepare_storage_dir` (`settings.rs:525-528`), which calls `root_of`. `/tmp/tapkvm-bk` isn't a storage location, so `root_of` returns `Err` (`storage_locations.rs:101`) and the API answers 400. The response has no `.schedule`, so the test sees "null".
  3. Every `/api/backup/run` then fails with "no backup directory configured" (`monitor.rs:100-102`). The `.path` check, the rotation check and the audit check (the audit is only written on success, `settings.rs:539`) all fail as a result.
  4. The unit test writes `backup.dir` straight into the database (`tests/ops.rs:148-150`), so it never exercises the API path. The change came in `3b70e53` (D97). `docs/HANDOVER.md` still says 204/204.
- **Solution options (for brainstorming / research):**
  - **Option A (minimal): fix the test.** In `tests/e2e/e2e.sh:170-175`, use a folder inside a storage location: `/var/lib/tapkvm/storage/backups` (internal root, `storage_locations.rs:48-50`), and check the rotation with `/api/files/list` on that folder.
    - Pros: one-line-level change; matches D97; works in Docker and on every board.
    - Cons: the test would still not catch the same drift if the API contract changes again.
  - **Option B (minimal plus guard): A, plus an API test.** Add a test in `src/tests/api.rs` that posts `/api/backup/schedule` with a folder outside every location (expect 400) and with one inside (expect 200 and `schedule: "daily"`).
    - Pros: unit tests then catch this class of drift, which they missed this time (`tests/ops.rs:145-159` writes the database directly).
    - Cons: the API test needs a small storage root in the test app.
  - **Option C (product change, not recommended without the owner): also accept a typed path again.** D97 deliberately removed typed paths ("the root helper would write a backup to any folder typed there, `/etc` included"), so this would reverse a decision.
  - **What to research / verify before picking:** whether the e2e Docker config exposes `<data_dir>/storage` as writable; update the "204/204" line in `docs/HANDOVER.md` after the fix.
  - **Current leaning:** B.

#### BKP-2 [LOW]: the API creates the folder before it finishes validating
- **Location:** `api/settings.rs:525-535`. The folder is created on line 526, before the `..` check (529) and the `keep` check (532-535).
- **Quick fix:** move the folder creation (`settings.rs:525-528`) after the checks at lines 529-535. No real design choice.

#### BKP-3 [HIGH]: a restore brings back revoked access
- **Location:** `netd_admin/backup.rs:269-290`; `restore_sync.rs:108-140` (merges only `settings`); `main.rs:576-596`; schema `db/mod.rs:43-90` and `:135` (`totp_secret`).
- **Mechanism:** the whole database is replaced. Users, `pw_hash`, `totp_secret`, `sessions`, `devices.revoked`, `ha_logins` and `recovery_codes` all go back to their state at backup time. App tokens last 365 days by default (`deploy/config.example.toml:20`).
- **Impact:** deleted admins, revoked laptops and reset second factors work again. This holds on every board.
- **Solution options (for brainstorming / research):**
  - **Option A (strict, simplest): the backup is a configuration, not an identity store.** At startup when `restored` (`main.rs:577`), delete every `sessions` row and mark every `devices` row revoked. Keep the restored users, so the admin's passwords come back.
    - Pros: small, DB-only change (pure SQLite on every board); guarantees that no stolen token or cookie works again.
    - Cons: every app has to pair again; deleted users, old passwords and reset TOTP secrets from the backup still return, because they live in `users`.
  - **Option B (keep current security state): carry the auth tables over from `tapkvm.db.before-restore`.** The tables are `users` (including `totp_secret`), `user_groups`, `user_perms`, `devices`, `sessions`, `recovery_codes` and `ha_logins`. The restore then brings back settings, not accounts.
    - Pros: follows the principle D92 already uses for newer settings ("settings of features added since the backup was made … are carried over from the database being replaced", `restore_sync.rs:6-14`); today's revocations survive.
    - Cons: restoring onto a fresh SD card, where the "current" database is freshly initialised with only the first admin, would lose the backed-up accounts. It needs a rule for that case, for example "fresh install → use the backup's accounts but revoke all devices and sessions".
  - **Option C (owner chooses per restore): a restore option "Keep current accounts and security (recommended)" or "Restore accounts from the backup".** Both choices always revoke sessions and device tokens; the choice is audited.
    - Pros: covers both disaster recovery (new card) and rollback (same box); explicit for SOC 2.
    - Cons: needs UI, API and CLI changes plus docs; more tests.
  - **What to research / verify before picking:** whether `carry_over_audit` (`main.rs:589-594`) can also carry tables; how a fresh install is detected (for example no users besides the initial admin, or `meta.version` absent); the restore UI/API contract in `docs/PROTOCOL.md`.
  - **Current leaning:** C with B as the default, plus A's session and device revocation in every case.

#### BKP-4 [HIGH]: backups miss OS state that TapKVM manages
- **Location:** `netd_admin/backup.rs:10-18`.
- **Missing:** Linux users and sudoers; `authorized_keys`; `/etc/hostname`; `<data_dir>/edid.txt` (`input.rs:82`); `<data_dir>/media` (`kvm/media.rs:34`); `<data_dir>/clients` (`api/ops.rs:478`); `cert.self.pem` and `key.self.pem` (`tls.rs:88-89`); auto-update config; Lynis history.
- **Solution options (for brainstorming / research):**
  - **Option A (minimal): add the missing files owned by TapKVM, and document the rest.** Add to `BACKUP_PATHS` (`backup.rs:10-18`): `<data_dir>/edid.txt`, `<data_dir>/cert.self.pem`, `<data_dir>/key.self.pem`, and `/etc/hostname`. State in `docs/OPERATIONS.md` that Linux users and SSH keys are not included.
    - Pros: small change; no new format.
    - Cons: still misses accounts and keys; uses absolute paths, so it inherits the BKP-7 hard-coding.
  - **Option B (clean, long-term): a logical manifest.** Add `manifest/accounts.json` to the archive. Each account has: name, whether it may use sudo, whether passwordless sudo is on, and its SSH **public** keys. Add `/etc/hostname`. Media images and client builds are opt-in because of size.
    - Restore replays accounts through the existing netd user and key functions, which must first stop relying on group names (PORT-3).
    - Pros: portable across distros, because it carries no UIDs, shells or group names; works for BKP-8 cross-board restores.
    - Cons: new schema to version (tie into D92's version stamp); must not export password hashes (privacy); accounts that TapKVM didn't create need a rule.
  - **Option C (full system copy): archive `/etc/passwd`, `/etc/shadow`, `/etc/group`, `/etc/sudoers.d` and home `authorized_keys`.**
    - Pros: complete.
    - Cons: not portable across distros (UIDs, system accounts, sudo layout differ); carries every password hash; conflicts with restoring onto a different OS. Not recommended.
  - **What to research / verify before picking:** which accounts count as "TapKVM-managed" today (`netd_admin/users.rs`, `is_login_user`); whether `/etc/hostname` changes need a reboot to take effect; how D92's `meta.known_keys` handles a new manifest.
  - **Current leaning:** B, and include A's files inside B's layout.

#### BKP-5 [MEDIUM]: plaintext backups holding every secret, on filesystems without permissions
- **Location:** `backup.rs:10-18`, `:152`; `netd_usb.rs:116` (USB drives must be vfat, exfat or ntfs); `db/mod.rs:116-124`, `:135`.
- **Solution options (for brainstorming / research):**
  - **Existing pieces (verified in `Cargo.lock`):** present: `argon2` 0.6.0 (passwords, `auth.rs:25`: 8 MiB, 2 passes, 1 lane), `aes-gcm` (0.10.3 and 0.11.0-rc.4, pulled in by dependencies), `chacha20` and `poly1305` (separate crates), `hkdf`, `hmac`, `sha2`, `zeroize`, `ring` (Ed25519 for D89 packages), `flate2`. Absent: `age`, `chacha20poly1305`, `tar` crate, `scrypt`, `zstd`.
  - **Option A (no new dependency): sign, don't encrypt; or encrypt with existing primitives.** Use `ring` Ed25519 (already used by `tapkvm-pkg`) to **sign** archives, which gives integrity and authenticity, and add a hand-built chunked AEAD from `chacha20` + `poly1305` + `hkdf` + `argon2` for confidentiality.
    - Pros: no new crate; signing alone stops tampered restores (BKP-9).
    - Cons: a hand-built AEAD framing is easy to get wrong (nonces, chunk order, truncation); signing doesn't hide secrets on a lost USB stick.
  - **Option B (small new dependency): the `age` format.** Passphrase mode, or an X25519 recipient where the public key lives on the box and the private identity is downloaded once and kept offline, with the passphrase as recovery. `age` encrypts payloads in 64 KiB chunks, so streaming memory stays small.
    - Passphrase memory cost is scrypt: about 128 × N × r bytes, r = 8, so about 32 MiB at log₂N = 15 and about 128 MiB at log₂N = 17 (scrypt's recommended value).
    - `age` picks the work factor to take about 1 s **on the encrypting machine** and stores it in the header. A backup made on a fast PC can therefore demand much more memory when restored on a Pi Zero.
    - Pros: a standard, audited format that users can decrypt with the `age`/`rage` CLI; streaming.
    - Cons: new dependency tree (`scrypt` included) to review against D35; scrypt memory on 512 MB ARMv6; needs an explicit work-factor cap when decrypting (`set_max_work_factor`).
  - **Option C (small new dependency, tuned): the `chacha20poly1305` crate (RustCrypto, STREAM chunked mode) with a key derived by the existing `argon2`.**
    - **Passphrase mode:** scheduled backups can't use it unless the passphrase is stored on the box.
    - **Machine-key mode:** a random backup key wrapped by a key derived from the admin passphrase, so scheduled backups need no passphrase on the box. The wrapped key can be re-wrapped for a new passphrase.
    - Pros: Argon2 memory is explicit and bounded (the project already uses 8 MiB for logins), and ChaCha20-Poly1305 is fast on CPUs without AES, which the project already relies on (`tls_server.rs:4-9`: 129 Mbit/s ChaCha20-Poly1305 against about 8 Mbit/s AES on a Pi Zero).
    - Cons: a custom container format to specify and test; one new crate.
  - **What to research / verify before picking:** the dependency trees and licences of `age` and `chacha20poly1305` (`cargo deny`); benchmark key derivation on the Pi Zero W; whether old plaintext backups must stay restorable (yes, read-only support); owner preference (the choice is theirs, and gets a DECISIONS entry).
  - **Current leaning:** C with machine-key plus recovery passphrase, keeping plaintext readable for old backups; B if a standard, CLI-decryptable format matters more.

#### BKP-6 [MEDIUM]: `BackupToDir` doesn't validate the snapshot path
- **Location:** `netd/handle.rs:453`; `backup.rs:122-161` (only `is_file`, line 137). Compare `backup.rs:185-187` (`handed_over`, lines 167-183) and `backup_dir_allowed` (lines 94-102).
- **Solution options (for brainstorming / research):**
  - **Option A (minimal): apply the existing checks.** In `backup_to_dir`, call `handed_over(db_snapshot, ".db")` (as `backup()` does at `backup.rs:186`), and require `storage_locations::root_of(dir, data_dir)` for `dir`, so netd enforces the same D97 rule as the API.
    - Pros: reuses tested code; no design change.
    - Cons: `handed_over` compares the parent with `runtime_dir()` (`backup.rs:170`), which must resolve to the same folder in netd and the server. Check that `TAPKVM_RUNTIME_DIR` is set for netd (the netd unit has no `TAPKVM_RUNTIME_DIR` in `deploy/tapkvm-netd.service`), otherwise a valid snapshot could be refused.
  - **Option B (clean): netd chooses the snapshot itself.** netd reads the flushed DB, or the server sends the snapshot bytes over the socket, so no path crosses the boundary.
    - Pros: removes the path parameter entirely.
    - Cons: the DB lives in RAM and the disk copy can lag (`db/persistence.rs`), so netd would need the server's snapshot anyway; bigger protocol change.
  - **Option C (defence in depth): A plus SEC-1's peer-credential check.**
  - **What to research / verify before picking:** the runtime folder each process sees (`app.rs:119-127`, where it falls back to the temp dir); Docker compose paths.
  - **Current leaning:** A, after confirming the runtime folder, together with SEC-1.

#### BKP-7 [LOW]: restore hard-codes `/var/lib/tapkvm`
- **Location:** `backup.rs:12-13`, `:65`, `:248`, `:272`, `:277`, against `config.rs:140`, `main.rs:576` and `tls.rs:18-19`.
- **Quick fix:** derive paths from `cfg.server.data_dir`. **Alternative:** Option B of BKP-8 moves to normalised names inside the archive, which fixes this as a side effect.

#### BKP-8 [MEDIUM]: restore is fire-and-forget, not atomic, and blind to the board
- **Location:** `backup.rs:264-296`; `main.rs:576-596`; `deploy/config.example.toml:16`, `:28`, `:53`, `:70`.
- **Mechanism:**
  - The API replies `{"restarting": true}` before the work starts (line 296).
  - `cp before-restore` runs before `tar` (272-273). If `tar` fails partway, the server still starts (290) and treats the box as "restored".
  - `config.toml`, including the capture device, ALSA device and Wi-Fi interface, is overwritten as is.
  - netd isn't restarted.
- **Solution options (for brainstorming / research):**
  - **Option A (minimal hardening of today's flow):**
    - Create `tapkvm.db.before-restore` only after a successful extraction, or delete it when `tar` fails.
    - Record the restore result in a file that the server reads at start, and audit a failure.
    - Keep the host-bound `config.toml` keys of the target.
    - Pros: small; removes the false "restored" state.
    - Cons: still not atomic; the API still answers before the work is done.
  - **Option B (clean, long-term): staged, verified, atomic restore with preflight.**
    - 1. Unpack into staging.
    - 2. Verify.
    - 3. Preflight-compare the board, arch and OS recorded in a manifest.
    - 4. Keep host-bound keys.
    - 5. Swap file by file with renames, keeping the old copies for rollback.
    - 6. Restart through one service-control helper chosen by the OS profile's `init`.
    - Report progress and result through status, events and alerts.
    - Pros: no partial state; cross-board safe (with PORT-1); fits the §5 design.
    - Cons: more code; staging space (PORT-5).
  - **Option C (strict): B plus a signed or encrypted archive (BKP-5), so only authentic backups can be staged.**
  - **What to research / verify before picking:** whether the target filesystems allow rename across staging (stage on the same filesystem as the target); which `config.toml` keys are host-bound (`deploy/config.example.toml:16,28,53,70`, plus `network.netd_socket`, `kvm.*`); how the update rollback (D89) keeps copies, to reuse its pattern.
  - **Current leaning:** B, with A as an immediate stopgap if restore is needed before B lands.

#### BKP-9 [LOW]: a tampered archive can change ownership and modes of `/etc` and `/var`
- **Location:** `backup.rs:62-75` (bare `etc/`, `var/` and similar entries are allowed), `:273` (GNU `tar -xzf` run as root).
- **Solution options (for brainstorming / research):**
  - **Option A (one line):** reject bare directory entries (`etc/`, `var/`, `var/lib/`, …) in `restore_entry_allowed` (`backup.rs:62-75`). Real backups never contain them (`backup_args` lists explicit paths, lines 78-90).
  - **Option B (portable):** extract into staging, then install the known files from Rust with explicit modes. This avoids GNU-only flags (BusyBox `tar` lacks `--ignore-failed-read`) and the Rust `tar` crate's path checks (`unpack_in` rejects `..`), if the project accepts a new crate (it isn't in `Cargo.lock`).
  - **Current leaning:** A now, B as part of BKP-8 Option B.

### 3.2 Security

#### SEC-1 [MEDIUM]: the netd IPC boundary trusts every peer
- **Location:**
  - `netd/mod.rs:361-363`: socket `0660`, group `tapkvm`.
  - `netd/mod.rs:441-449`: no peer-credential check, unbounded `read_line`.
  - `netd_term.rs:43-56`: `account()` accepts `root`.
  - `netd/mod.rs:461-474`: the terminal request never checks the terminal feature switch.
- **Solution options (for brainstorming / research):**
  - **Option A (minimal): peer check and size limit.** Call `UnixStream::peer_cred()` (tokio "full" features; available for `target_os = "linux"` with no libc or arch restriction) and accept only the `tapkvm` UID, looked up at runtime, or UID 0. Read the request line with a limit (`take(...)`).
    - Pros: small; portable across musl and all five targets.
    - Cons: still trusts the whole server process.
  - **Option B (policy inside netd): A, plus netd enforcing feature policy.**
    - Read root-owned policy (terminal enabled, allowed terminal accounts, refuse UID 0) from a root-owned file that the server can only change through an audited netd request.
    - Pros: a compromised server can't switch on the terminal or get a root shell unless the policy allows it.
    - Cons: policy must stay in sync with the DB settings (a new "settings vs OS state" sync point, so add a reconcile step).
  - **Option C (strict): B, plus a separate group or user for admin operations, or per-operation confirmation.** Much larger change; likely not worth it for a single-purpose device.
  - **What to research / verify before picking:** whether dev or Docker runs the server as another user (dev server without netd, `docker/compose.server.yml`); whether tests connect to netd as the test user.
  - **Current leaning:** B.

#### SEC-2 [LOW]: read-only GET requests renew elevation
- **Location:** `api/mod.rs:152-185`, renewal at line 164. The docs say otherwise: `auth.rs:342-345`, `sessions_cfg.rs:4-5`. Example: `api/system.rs:304`.
- **Quick fix:** in `need()` (`api/mod.rs:163-165`), renew only for non-GET/HEAD requests.
  - **Alternative if the UI polls through POST:** mark background requests explicitly.
  - **Optional:** an absolute cap measured from the original elevation.

### 3.3 OS integration

#### OS-1 [LOW]: the systemd sandbox doesn't follow configurable paths
- **Location:** `deploy/tapkvm-server.service:38-41`; `config.rs:31`; `deploy/config.example.toml:16`; `storage_locations.rs:89` (`/run/media`).
- **Mechanism:** server-side writes outside `/var/lib/tapkvm`, `/media` and `/mnt` fail with EROFS. Example: virtual-media uploads are written by the server process (`kvm/media.rs:195`, `:214`).
- **Solution options (for brainstorming / research):**
  - **Option A:** the installer writes a drop-in `ReadWritePaths=` built from the configured `data_dir` and `media_dir`, plus `-/run/media`. The same list feeds any future non-systemd service file.
  - **Option B:** A, plus a startup check in the server that each configured writable folder is actually writable, with a clear error and a security-check entry.
  - **Current leaning:** B.

#### OS-2 [LOW]: the diagnostics bundle hard-codes Pi details
- **Location:** `backup.rs:312` (`vcgencmd`), `:316` (`/dev/video0`), `:318` (`/boot/firmware/config.txt`). Compare `sysinfo.rs:91`, which gates on the board profile correctly.
- **Solution options (for brainstorming / research):**
  - **Option A:** add `[diagnostics]` commands to `board.toml` and use `cfg.video.device`.
  - **Option B:** A, plus log and network commands chosen from the OS profile (`init`, `network`), once PORT-6 makes the profile available at runtime.
  - **Current leaning:** A now, B with PORT-6.

#### OS-3 [LOW]: the hardening "protocols_off" item clashes with the Modules page
- **Location:** `netd_hardening.rs:68`; `modules.rs` never mentions the blocked modules.
- **Quick fix:** in `modules.rs`, refuse or warn about modules in `netd_hardening::BLOCKED_MODULES` while `protocols_off` is applied, and offer to undo that item. No real design choice.

### 3.4 Logic and runtime

#### LOG-1 [LOW]: the restore marker can make "after restore" work repeat at every start
- **Location:** `main.rs:576-596`, `:779-786`.
- **Quick fix:** after one restore attempt, rename `tapkvm.db.before-restore` to a dated `*.failed` name, or store a done marker in the database.

### 3.5 New in Revision 2: multi-arch, multi-OS and board-agnostic findings

#### PORT-1 [MEDIUM]: a cross-board restore can leave the box without Wi-Fi
- **Location:**
  - `netd/nm.rs:116-131`: `wifi_keyfile` and `hotspot_keyfile` write `interface-name={iface}`.
  - `netd_admin/backup.rs:14`: the keyfiles are backed up.
  - `backup.rs:278`: only `nmcli connection reload` after a restore.
  - `deploy/config.example.toml:70`: `wifi_iface = "wlan0"`.
- **Mechanism:** NetworkManager only uses a profile on the interface named in `interface-name=`. A backup from a Pi (`wlan0`), restored onto an x86 box or a board with a USB Wi-Fi stick (predictable names such as `wlp2s0` or `wlx…`), brings back profiles that never match. It also brings back the old `wifi_iface` in `config.toml`, which BKP-8 doesn't protect.
- **Impact:** a headless box can lose its network after a restore. The hotspot and self-repair may help only if they still point at the right interface, but they read the same restored `wifi_iface`.
- **Research (verified):** the NetworkManager manual says of `connection.interface-name`: "If not set, then the connection can be attached to any interface of the appropriate type". Setting it "restricts the interfaces a connection can be used with, and if interface names change or are reordered the connection may be applied to the wrong interface". For names that can't easily stay the same (USB devices), "this property should not be used".
- **Solution options (for brainstorming / research):**
  - **Option A (minimal): keep the target's `wifi_iface` and rewrite restored profiles.** On restore, set `interface-name` in the restored `tapkvm-*.nmconnection` files to the target's Wi-Fi interface.
    - Pros: small change in netd; no change to how new profiles are written.
    - Cons: restore has to edit keyfiles; the target interface has to be detected reliably.
  - **Option B (clean): stop pinning client Wi-Fi profiles.** Omit `interface-name` from new `wifi_keyfile` profiles (`netd/nm.rs:116-118`), so they attach to any Wi-Fi interface. Keep it for the hotspot if the AP must stay on a specific radio.
    - Pros: profiles survive interface renames and board changes by design.
    - Cons: on a box with two Wi-Fi adapters, NetworkManager may pick the other one; needs a test with the self-repair and watchdog logic, which use the configured interface.
  - **Option C (explicit mapping): in the restore preflight (BKP-8), show "backup Wi-Fi interface wlan0 → target wlp2s0" and let the admin confirm or choose.**
    - Pros: visible and safe for unusual hardware.
    - Cons: UI work; headless restore from the CLI needs a flag.
  - **What to research / verify before picking:** how the target Wi-Fi interface is detected (`wifi_cap.rs`); behaviour with a USB Wi-Fi stick; whether the keyfile fallback path (D81) depends on the interface name.
  - **Current leaning:** B for new profiles, plus A inside restore for old backups.

#### PORT-2 [MEDIUM]: client self-update can't tell ARMv6 from ARMv7 and has no RISC-V key
- **Location:**
  - `crates/tapkvm-client/src/update.rs:124-158`: `platform_key_for` accepts only `x86_64`, `aarch64` and `arm`; every 32-bit ARM build reports `"arm"`; other arches get `None`.
  - `crates/tapkvm-server/src/api/ops.rs:461-470`: `valid_platform` uses the same list.
  - Builds exist for both `armv6l` and `armv7l`, and for `riscv64` (`scripts/lib/target.sh`).
- **Mechanism:** an ARMv6 client (Pi Zero W, Pi 1) and an ARMv7 client both ask for `linux-arm[-headless]`. Whichever build is published under `<data_dir>/clients/linux-arm` goes to both. The client only checks version, SHA-256 and size (`update.rs:397-404`), so an ARMv7 binary would install on ARMv6 and fail with an illegal instruction. RISC-V clients get `None` and never update.
- **Research (verified):**
  - `std::env::consts::ARCH` is `"arm"` for both ARMv6 and ARMv7 targets, so it can't tell them apart.
  - Cargo gives a `build.rs` the full target triple in `TARGET`. The `arm` architecture component means ARMv6; `armv7` means ARMv7-A (rustc platform support docs).
  - ARMv6 code also runs on ARMv7-A, but not the other way round.
  - Neither `crates/tapkvm-client` nor `crates/tapkvm-server` has a `build.rs` today.
- **Solution options (for brainstorming / research):**
  - **Option A (minimal): a `build.rs` exporting `TARGET`, mapped to precise keys** such as `linux-armv6-musl`, `linux-armv7-musl`, `linux-riscv64-musl`. Update `valid_platform` (`api/ops.rs:461-470`) and the publishing layout.
    - Pros: exact, no runtime probing.
    - Cons: old clients still send `linux-arm`, so the server needs a compatibility rule.
  - **Option B (runtime detection): keep `"arm"` and let the client report its ARM version,** for example from `/proc/cpuinfo` or the ELF attributes, or send the full triple as a second query field.
    - Pros: no build script.
    - Cons: runtime parsing; `/proc/cpuinfo` formats differ; more fragile.
  - **Option C (compatibility rule for old keys):** `linux-arm` always serves the ARMv6 build, which runs on ARMv6 and ARMv7. New clients use precise keys.
    - Pros: safe for already-deployed clients.
    - Cons: ARMv7 clients get the slower ARMv6 build.
  - **What to research / verify before picking:** which keys already-released clients send; how `scripts/build-all.sh` and `release.sh` name client outputs; whether the server runs on RISC-V hosts that publish client builds.
  - **Current leaning:** A plus C.

#### PORT-3 [MEDIUM]: "sudo" accounts may get no sudo on wheel-based distros
- **Location:**
  - `netd_compliance.rs:27-30`: `sudo_group()` returns `sudo` if that group exists, otherwise `wheel`.
  - `netd_admin/users.rs:94-97`: `useradd`, then `usermod -aG <group>`.
  - `netd_admin/users.rs:76`: the page reports `sudo: true` based on group membership alone.
  - Nothing in `scripts/`, `deploy/` or `packaging/` mentions `wheel` (searched).
- **Mechanism:** whether `wheel` grants sudo depends on that distro's default `/etc/sudoers`. It does on Fedora and Enterprise Linux. Arch ships the `%wheel` line commented out, and openSUSE's default sudoers works differently. On those systems, an account made as "sudo" can't use sudo, while the page says it can.
- **Impact:** admin accounts appear to work and then fail. If password login is later turned off, sudo may become unreachable over SSH.
- **Research (verified from distro documentation):**
  - **Debian and Ubuntu:** admins are in the `sudo` group (`%sudo ALL=(ALL:ALL) ALL`).
  - **Fedora and Enterprise Linux:** admins are in `wheel`.
  - **Arch:** the `%wheel` line in the default `/etc/sudoers` is commented out. Drop-ins in `/etc/sudoers.d/` are supported; names containing `.` or `~` are ignored, and a syntax error in any file breaks sudo.
  - **openSUSE:** by default `Defaults targetpw`, so sudo asks for the **root** password. The `wheel` policy comes from an extra package.
  - The project already validates its NOPASSWD file with `visudo -cf` and `visudo -c` (`netd_compliance.rs:10`, `:129`, `:149`).
- **Solution options (for brainstorming / research):**
  - **Option A (distro profile): add `sudo_group` (and whether that group grants sudo by default) to `distros/*/os.toml`.** Use it instead of `sudo_group()` (`netd_compliance.rs:27-30`).
    - Pros: follows D69 (OS facts in `distros/`).
    - Cons: still wrong when the admin changed the distro default (for example Arch with `%wheel` enabled, or openSUSE with the wheel policy).
  - **Option B (clean, distro-independent): TapKVM's own sudoers drop-in.** Write `/etc/sudoers.d/tapkvm-sudo-<user>` containing `<user> ALL=(ALL:ALL) ALL`, checked with `visudo -cf`, like the NOPASSWD file.
    - Pros: works whatever the distro's group policy; easy to undo; easy to back up logically (BKP-4).
    - Cons: on openSUSE with `targetpw`, the rule still asks for the root password, which is correct but surprising; group membership (for example `wheel` for polkit) isn't granted.
  - **Option C (verify, don't assume): report sudo rights from `sudo -l -U <user>`** (as root) instead of group membership (`users.rs:76`), and combine with A or B.
    - Pros: the page tells the truth on every distro.
    - Cons: output parsing; `sudo` must be installed.
  - **What to research / verify before picking:** whether `sudo` is installed by default on every supported OS (`distros/*/packages`); `sudo -l` output format differences; whether polkit matters for any TapKVM feature.
  - **Current leaning:** B plus C.

#### PORT-4 [LOW]: USB gadget text contradicts the board data, and the UDC choice ignores the board
- **Location:**
  - `netd_kvm.rs:271-273` (`NO_UDC`): "Other Pi models have none".
  - `boards/raspberrypi/pi-4/board.toml`: `[usb_gadget] supported = true`, port "USB-C".
  - `netd_kvm.rs:265-269`: `udc_name` takes the **first sorted** entry in `/sys/class/udc`.
- **Impact:** Pi 4 users are told it can't work when the board file says it can. On boards with more than one UDC, the wrong controller can be bound.
- **Quick fix:** build `NO_UDC` from `board::current().usb_gadget.{supported,port}`.
  - **Design choice for several UDCs:** add an optional `udc` to `board.toml`, or prefer a UDC whose driver matches `udc_module`. Leaning: the board field.

#### PORT-5 [LOW]: restore staging lives in RAM on small boards
- **Location:**
  - `netd_admin/mod.rs:36`: `RUN_DIR = "/run/tapkvm"`, which is tmpfs on systemd systems.
  - `netd_admin/mod.rs:38`: `MAX_RESTORE = 200 MiB`.
  - `backup.rs:220-248`: the upload and a DB extraction both go into `RUN_DIR`.
- **Impact:** on 512 MB boards (Pi Zero W, `hwprofile.rs` small-RAM tier), a large backup competes with the RAM database and GStreamer for memory, or fails partway when the tmpfs fills.
- **Solution options (for brainstorming / research):**
  - **Option A:** check free space with `statvfs` before receiving, and refuse with a clear message.
  - **Option B:** A, plus staging on the data filesystem (`<data_dir>/.restore`) when `hwprofile` reports little RAM (`hwprofile.rs:63-64`, under 1 GB). This adds SD writes only during a restore.
  - **Current leaning:** B.

#### PORT-6 [LOW]: the OS profile isn't read at runtime, and the root helper hard-codes systemd, NetworkManager and GNU tar
- **Location:**
  - `distro/mod.rs:54`, `:156-158`, `:184`: `package_manager`, `network` and `init` are exported only to the installer.
  - At runtime, `distro::current()` is only used for display (`sysinfo.rs:80`).
  - `systemctl` appears in 10 netd modules (`netd_time.rs`, `netd_usb.rs`, `netd/handle.rs`, `netd/mod.rs`, `netd_admin/backup.rs`, `netd_admin/ssh.rs`, `netd_compliance.rs`, `netd_hardening.rs`, `netd_firewall.rs`, `netd_shares.rs`), `journalctl` in 4, and `nmcli` in 4.
  - GNU-only `tar` flags: `backup.rs:80-81`, `:189-190`.
- **Impact:** none on supported OSes. With `--force-os` (`distros/README.md`) on DietPi or Alpine, these features fail one by one at runtime instead of being refused clearly. Each future port has to change many files.
- **Solution options (for brainstorming / research):**
  - **Option A (minimal): a startup self-check.** If the OS profile is unsupported (`supported = false`), log and show its `missing` text, and disable the features that need systemd or NetworkManager cleanly.
  - **Option B (clean): runtime interfaces** for services, logs and network, chosen from the OS profile's `init` and `network` fields, replacing direct `systemctl`, `journalctl` and `nmcli` calls over time.
  - **Archive part:** replace GNU `--transform` (`backup.rs:81`, `:190`) by staging the snapshot under the target name, or by a Rust `tar` writer (new crate).
  - **What to research / verify before picking:** whether Alpine or DietPi support is planned (ROADMAP); how many call sites would move.
  - **Current leaning:** A now; B only if a non-systemd OS is planned.

#### PORT-7 [LOW]: sshd reload differs between features
- **Location:**
  - `netd_admin/ssh.rs:320-330`: `try-reload-or-restart ssh`, then `sshd`, then `pkill -HUP` without systemd. This handles socket-activated ssh on Ubuntu 24.04 and later.
  - `netd_admin/backup.rs:288` and `netd_hardening.rs:238`: `reload ssh` with `Result::or(run(... "sshd" ...).await)`. Rust evaluates the argument of `or` eagerly, so **both** reloads always run, and there is no fallback without systemd.
- **Impact:** a double reload where `sshd` is an alias of `ssh`. The behaviour differs from the SSH page.
- **Quick fix:** move the reload logic of `netd_admin/ssh.rs:320-330` into a shared `reload_sshd()` and use it in `backup.rs:288` and `netd_hardening.rs:238`.
  - **Optional:** put ssh service names in the OS profile later.

## 4. Backup completeness matrix

| Stateful component | Where it lives | In backup? | Restored cleanly? | Portable across boards and OSes? | Gap |
|---|---|---|---|---|---|
| Settings (features, jobs, automations, macros, shares, firewall rules, alerts) | `tapkvm.db settings` | Yes | Yes (D92 merge) | Mostly; host-bound keys need keeping (BKP-8) | BKP-8 |
| Users, groups, permissions | `tapkvm.db` | Yes | Brings back the old state | Yes | BKP-3 |
| Sessions, tokens, recovery codes, TOTP | `tapkvm.db` | Yes | Revoked items return | Yes | BKP-3, BKP-5 |
| HA logins (HA1) | `tapkvm.db` | Yes | Yes | Yes | BKP-5 |
| Audit and events | `tapkvm.db` | Yes | Later entries carried over | Yes | none |
| `config.toml`, hotspot, firewall.json, share credentials, update keys | `/etc/tapkvm` | Yes | Overwritten | **No:** device, ALSA, interface and data_dir are host-specific | BKP-8, PORT-1 |
| TLS certificate and key | `/var/lib/tapkvm/*.pem` (fixed path) | Yes | Yes | Yes, if `data_dir` is the default | BKP-7 |
| Wi-Fi profiles | NM keyfiles | Yes | `nmcli reload` only | **No:** tied to `interface-name` | PORT-1 |
| SSH drop-in `10-tapkvm.conf` | `sshd_config.d` | Yes | Yes (G6 guard) | Yes | PORT-7 |
| Hardening files | `/etc/...` | No | Rebuilt from the applied list | Yes | items applied now but not in the backup stay |
| Kernel modules list | `modules-load.d` | Yes | Yes | Board-dependent (module may not exist) | OS-3 |
| Journald setting, NTP | drop-ins | No | Rebuilt at start or by job | Yes | none |
| Linux accounts and sudo | `/etc/passwd`, `/etc/shadow`, `sudoers.d` | **No** | No | Needs a logical manifest | BKP-4, PORT-3 |
| SSH authorized keys | `~/.ssh` | **No** | No | Yes, as logical data | BKP-4 |
| EDID, media, client builds, hostname | `<data_dir>/*`, `/etc/hostname` | **No** | No | EDID and media yes; client builds per platform key | BKP-4, PORT-2 |
| Share mounts | systemd units | No | Re-created | Yes on supported OSes | none |
| USB drive mounts | systemd units | No | Not re-created | Drive UUIDs are host-specific | add drives again |

## 5. Portable backup and restore architecture: design forks as options

The layout below is a **starting proposal**, not a decision. Each fork lists options for the implementing agent to research and choose from. Every choice that changes behaviour gets a `docs/DECISIONS.md` entry listing all options (`AGENTS.md` rule 2).

**Proposed layout** (no absolute OS paths):
- `manifest.json`: schema version; TapKVM version; source `board.id`, arch (full target triple, see PORT-2), OS profile `id` and `init`; created-at time; list of sections.
- `portable/`: DB snapshot, logical account manifest (BKP-4), EDID, and media as an opt-in.
- `host/`: board- and OS-bound values, kept for information and optional mapping only: `config.toml` host keys, Wi-Fi interface, UDC, USB drive UUIDs.
- `secrets/`: TLS key, PSKs, share credentials.

The whole archive is wrapped in one authenticated container (Fork 1).

### Fork 1: archive protection (encryption and authenticity)
| Option | What | Pros | Cons |
|---|---|---|---|
| 1A. Sign only | Ed25519 signature with `ring` (already used by `tapkvm-pkg`, D89) | No new dependency; stops tampered restores (BKP-9) | Secrets stay readable on a lost USB stick (BKP-5) |
| 1B. `age` format | Passphrase (scrypt) and/or X25519 recipient | Standard format, decryptable with the `age` CLI; 64 KiB streaming chunks | New dependency tree (D35 review); scrypt memory depends on the encrypting machine (about 32 MiB at log₂N 15, about 128 MiB at 17), so cap it on restore |
| 1C. `chacha20poly1305` STREAM + `argon2` | Machine backup key wrapped by a key derived from the admin passphrase | Bounded Argon2 memory (project uses 8 MiB for logins); fast on ARMv6; scheduled backups need no stored passphrase | Custom format to specify; one new crate |

Current leaning: 1C, or 1B if CLI interoperability matters. Either way, keep reading old plaintext archives. See BKP-5.

### Fork 2: cross-board / cross-OS restore behaviour
| Option | What | Pros | Cons |
|---|---|---|---|
| 2A. Strict block + override | Refuse when board, arch or OS differs, unless `--force-restore` / a UI override | Simple; no surprises | Blocks legitimate migrations (dead Pi replaced by another board) |
| 2B. Safe-defaults auto-remap | Always keep the target's host-bound keys; remap Wi-Fi `interface-name` (PORT-1); report what was kept or changed | Works unattended and headless | Admin may not notice a changed capture device |
| 2C. Mapping review | Preflight shows a dry-run diff (backup → target) and the admin confirms or maps items; CLI uses 2B defaults | Transparent; handles unusual hardware | UI and API work |

Current leaning: 2B as the engine, with 2C's dry-run shown in the UI. 2A only for a newer TapKVM version, which D92 already refuses.

### Fork 3: Linux users and sudo on restore
| Option | What | Pros | Cons |
|---|---|---|---|
| 3A. Distro-profile group mapping | `sudo_group` in `distros/*/os.toml` | Fits D69 | Wrong when the distro default was changed (Arch `%wheel` commented out; openSUSE `targetpw`) |
| 3B. TapKVM-managed sudoers drop-in | `/etc/sudoers.d/tapkvm-sudo-<user>`, checked with `visudo -cf` | Distro-independent; easy to undo | Doesn't grant group membership used elsewhere (polkit) |
| 3C. Don't restore accounts; show a checklist | Restore lists accounts and keys to re-create by hand | Smallest change | Manual work after disaster recovery |

Current leaning: 3B, with sudo rights reported from `sudo -l -U` (PORT-3 Option C). 3C as the fallback when replaying fails.

### Fork 4: credentials after restore (BKP-3)
| Option | What | Pros | Cons |
|---|---|---|---|
| 4A. Revoke sessions and device tokens | Always | Small | Old users and passwords return |
| 4B. Keep current auth tables | Carry over from `before-restore` | Revocations survive | Fresh-install case needs a rule |
| 4C. Admin chooses | Restore dialog option | Covers both cases | UI/API work |

Current leaning: 4C, defaulting to 4B, with 4A always applied.

### Fork 5: archive tooling (create and extract)
| Option | What | Pros | Cons |
|---|---|---|---|
| 5A. Keep GNU `tar` | Current code | No change | GNU-only flags (`--transform`, `--ignore-failed-read`); root extraction side effects (BKP-9) |
| 5B. Stage + plain `tar` with basic flags | Snapshot copied to the archive name before packing | No GNU-only flags; works with BusyBox | Still relies on the external `tar` for extraction semantics |
| 5C. Rust `tar` + `flate2` | `flate2` already in `Cargo.lock`; `tar` crate not present | No external tool differences; `unpack_in` rejects `..` | New crate; extraction writes with archive metadata unless modes are set explicitly |

Current leaning: 5B short-term, 5C if other archive work justifies the dependency.

### Restore pipeline (proposal)
1. Decrypt and verify (Fork 1).
2. Preflight-compare the manifest with `board::current()`, the build target and `distro::current()`.
3. Show the dry-run diff (Fork 2).
4. Keep the target's host-bound values; remap Wi-Fi profiles (PORT-1).
5. Stage and swap atomically (BKP-8, PORT-5).
6. Handle credentials (Fork 4).
7. Replay the account manifest (Fork 3).
8. Restart through the service helper chosen by the OS profile's `init` (PORT-6).
9. Write an audit and alert summary.

**Tests:** cross-board fixtures (`boards/*/fixtures`) and cross-OS fixtures (`distros/*/fixtures`). Check that host keys are kept, that old plaintext archives still restore, and that a restore onto a different architecture round-trips.

## 6. Prioritised remediation roadmap

1. **Now (unblocks the gate):** BKP-1.
2. **Before the next deployment or any real restore:** BKP-3; BKP-8 together with PORT-1 (keep host keys, rewrite the interface); BKP-6.
3. **Before release (every target):** BKP-5 (encrypted streaming format); BKP-4 together with PORT-3 (logical accounts and TapKVM's own sudoers rule); PORT-2 (full-target client keys); SEC-1 (`peer_cred`, size cap, netd policy).
4. **Portability cleanup:** OS-2, PORT-4 (data from `board.toml`); PORT-6 (runtime OS interfaces, startup self-check); PORT-5; PORT-7; OS-1; BKP-9 (staging plus Rust install).
5. **Small items:** SEC-2, BKP-2, BKP-7, OS-3, LOG-1.

## 7. Still not deeply audited

- **SELinux and AppArmor:** there is no SELinux or AppArmor handling anywhere in `scripts/`, `deploy/`, `packaging/` or `crates/` (searched). Effects on Fedora/EL (enforcing) and openSUSE (AppArmor) are not verified: contexts of files moved by rename, custom ports, the netd socket.
- **32-bit `time_t` / Y2038** on the ARMv6 and ARMv7 musl targets: not checked.
- **Real runs on Rockchip, Jetson, i.MX and RISC-V:** pipelines and GPU encoders are covered only by the project's own unit tests; not inspected here.
- **Code not inspected:** RDP and IronRDP internals, RTSP parsing, the MQTT client, the `tapkvm-client` protocol code, `xtask`, `firmware/`, `packaging/*` scriptlets, `scripts/install/*` (beyond the profile wiring), `scripts/preflight/*`.
- **Firewall coexistence with firewalld and ufw** (G10): reviewed only at the rule-generation level (`firewall.rs:144-163`, `:345-361`).

## 8. Project name

The review also covered the switch from the working name to **TapKVM** (the owner's choice), done as the last step before the release builds so that functional changes and the rename stay in separate commits: crates, binaries, paths (`/etc/tapkvm`, `/var/lib/tapkvm`, `/run/tapkvm`), service units and account, environment variables (`TAPKVM_*`), USB and service strings, the logo and web icons, packaging and cache paths, then the git history and the project folder. A verified backup of the tree was taken first, and the full check and the Docker suite ran after the rename. See D110.
