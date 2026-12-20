# SOC 2 evidence map

Generated from the source by `src/tests/soc2.rs` (DECISIONS.md D135); don't edit by hand.
Regenerate: `TAPKVM_REGEN_SOC2=1 cargo test -p tapkvm-server soc2_evidence`.

For each Trust Services criterion TapKVM addresses: what it does, where (files under
`crates/tapkvm-server/src/`), the tests that pin it, the security checks that watch it on a
running device (Security checks → Checks, `compliance.rs`), and the audit events it leaves
(Logs & audit → Audit trail, hash-chained). This maps controls to evidence; it is not an
attestation, and a SOC 2 report covers an organisation, not a product.

## CC6.1 — Logical access: authentication, MFA, sessions, secrets at rest

Argon2id passwords with a length floor and a refused list; per-address and per-user rate limits; TOTP with replay protection and recovery codes, required for accounts that can make serious changes when `auth.require_totp` is on; elevation for serious actions; idle and absolute session limits; authenticator secrets encrypted with a device key, sealed in the TPM when there is one.

- **Code:** `auth.rs`, `api/public.rs`, `api/sessions.rs`, `api/mod.rs`, `sessions_cfg.rs`, `secretbox.rs`, `hwtrust/`, `totp.rs`
- **Tests:** `login_errors_and_rate_limit`, `totp_enrol_login_replay_and_disable`, `totp_recovery_codes_are_single_use_and_can_be_regenerated`, `required_authenticator_blocks_serious_changes_until_set_up`, `password_rules_apply_to_new_and_changed_passwords`, `password_rules`, `secrets_round_trip_and_are_bound_to_their_account`, `a_tpm_binds_then_removed_swapped_or_failing_fails_closed`
- **Security checks:** `admin_names` (Administrator names aren't the obvious ones); `dev_build` (Production build (no one-time sign-in codes)); `device_key` (Device key for secrets at rest); `first_run_file` (First admin password is no longer stored on the device); `hotspot_password` (Setup hotspot has its own password); `init_password` (First admin password was changed); `mfa` (Authenticator (2FA) for everyone who can use the admin page); `mfa_control` (Authenticator for everyone who can control the source); `mfa_required` (Authenticator required for accounts that can make serious changes); `password_length` (Passwords of 12 characters or more); `rdp` (Remote Desktop is off); `serial_console` (Serial console is off); `session_limits` (Sign-ins end in reasonable time); `ssh_password` (SSH accepts keys only (no passwords)); `ssh_root` (root can't sign in over SSH with a password); `sudo_nopasswd` (sudo asks for a password); `terminal` (Web terminal is off); `virtual_media` (Virtual media is off); `vnc` (VNC is off)
- **Audit events:** `auth.rules`, `device.delete`, `device.rename`, `device.revoke`, `elevate`, `elevate.drop`, `login`, `login.code`, `login.device`, `login.totp_browser_time`, `login.web`, `login_code.create`, `logout`, `pair`, `pair.codes_cancelled`, `pairing.create`, `password.change`, `security.secrets_encrypted`, `security.tpm_mismatch`, `security.tpm_unbound`, `session.app_sign_ins_shortened`, `session.revoke`, `session.revoke_others`, `session.times`, `sessions.revoke`, `totp.disable`, `totp.enable`, `totp.recovery_code`, `totp.recovery_codes.regenerate`, `totp.reset`

## CC6.2, CC6.3 — Provisioning, role changes, least privilege, access review

Eight built-in permission groups and custom ones; nobody grants what they don't hold or acts on an account with more permissions; disabling or demoting ends sessions; periodic access review page; SSH keys, Linux accounts and the web terminal behind their own permissions.

- **Code:** `perm.rs`, `api/users.rs`, `api/access_review.rs`, `netd_admin/users.rs`, `netd_admin/ssh.rs`, `terminal.rs`
- **Tests:** `last_admin_and_self_protection`, `access_matrix`
- **Security checks:** `admins` (Few accounts can change security, users or the system); `sudo_nopasswd` (sudo asks for a password); `terminal` (Web terminal is off)
- **Audit events:** `access.review`, `group.create`, `group.delete`, `group.update`, `init.create_admin`, `init.reset_admin`, `ssh.keys.download`, `terminal.close`, `terminal.open`, `terminal.settings`, `user.access`, `user.create`, `user.delete`, `user.disable`, `user.enable`, `user.password_reset`, `user.role`

## CC6.6 — Boundary protection: network exposure

Firewall managed with a confirm-or-roll-back step; every optional way in (Remote Desktop, VNC, RTSP, MQTT, metrics, plain LAN video, shares, USB, remote access through a Cloudflare tunnel) off by default, enabled only by an elevated security manager and flagged by a security check; TLS everywhere else.

- **Code:** `firewall.rs`, `netd_firewall.rs`, `tls.rs`, `tls_server.rs`, `rdp.rs`, `vnc.rs`, `rtsp.rs`, `plain.rs`, `tunnel.rs`, `netd_tunnel.rs`
- **Tests:** `access_matrix`, `the_tunnel_serves_the_apps_api_end_to_end`
- **Security checks:** `firewall_other` (Other firewall lets TapKVM's ports in); `ha_control` (Home Assistant controls TapKVM only over a safe path); `rdp` (Remote Desktop is off); `rtsp_public` (Home Assistant camera only on the home network); `serial_console` (Serial console is off); `vnc` (VNC is off)
- **Audit events:** `firewall.change`, `firewall.confirm`, `firewall.undone`, `ha.change`, `ha.login.create`, `ha.login.revoke`, `metrics.token.create`, `metrics.token.disable`, `rdp.end`, `rdp.login`, `rdp.settings`, `rdp.stills`, `share.remove`, `share.save`, `stream.plain_lan`, `tls.ciphers`, `tls.install`, `tls.self_signed`, `tunnel.off`, `tunnel.on`, `usb.add`, `usb.remove`, `vnc.end`, `vnc.login`, `vnc.settings`, `wifi.connect`

## CC6.7 — Data in transit and data leaving the device

File downloads, diagnostics bundles, logs and recordings only for their permission, each audited; plain-text transports documented as accepted risks with compensating controls (docs/SECURITY.md).

- **Code:** `netd_admin/files.rs`, `diagnose.rs`, `recording.rs`, `api/logs.rs`
- **Tests:** `access_matrix`
- **Security checks:** `ha_control` (Home Assistant controls TapKVM only over a safe path); `plain_links` (No unencrypted links to other systems); `stream_encrypted` (Video is encrypted in transit); `tls` (Encrypted connections with a trusted certificate)
- **Audit events:** `diagnostics.download`, `file.download`, `file.upload`, `file.view`, `logs.download`, `recording.delete`, `recording.download`, `recording.start`, `recording.stop`, `recording.view`

## CC7.1 — Configuration and vulnerability management

Security checks page with one-click fixes, system hardening re-applied when it drifts, Lynis scans, settings validated against one schema, scheduled jobs, clock trust; risky actions (a weak password, recordings on a disk that wears, a downgrade) go ahead only after an admin accepts the stated risk, which is audited and can be reset.

- **Code:** `compliance.rs`, `netd_compliance.rs`, `netd_hardening.rs`, `config_schema.rs`, `jobs.rs`, `clock.rs`, `risk.rs`
- **Tests:** `offered_fixes_and_accepted_fixes_are_the_same_list`, `device_key_and_hardware_clock_checks`, `acknowledgements_are_kept_only_for_saved_codes_and_their_target`
- **Security checks:** `lynis` (Lynis security scan); `os_runtime` (The system provides what TapKVM uses); `os_supported` (The operating system is one TapKVM supports); `reboot_needed` (Running the newest kernel); `services_current` (Services use current libraries); `updates` (Automatic security updates)
- **Audit events:** `automation.set`, `clock.set`, `clock.settings`, `clock.sync`, `compliance.fix`, `compliance.fix.result`, `db.flush`, `db.restored`, `hardening.reapply`, `job.run`, `job.schedule`, `risk.accepted`, `risk.reset`, `settings.change`, `storage.change`, `system.factory_reset`, `system.folder_not_writable`, `system.reboot`

## CC7.2 — Monitoring and anomaly detection

Hash-chained audit trail with verification and forwarding; alerts; hourly health check including the TPM and the hardware clock; control of the source (keyboard, power, console, input) audited, and so are the server stopping and the board restarting.

- **Code:** `db/logs.rs`, `audit_forward.rs`, `alerts.rs`, `health.rs`, `monitor.rs`, `kvm/`, `power.rs`, `console.rs`
- **Tests:** `every_change_is_audited`, `reads_clocks_from_sysfs_boot_clock_first`
- **Security checks:** `audit_chain` (Audit trail intact); `clock` (Clock synchronised); `db_flush` (Settings and audit trail saved to the system disk); `journal` (System log survives reboots); `rtc` (Hardware clock)
- **Audit events:** `alerts.change`, `alerts.test`, `audit.download`, `audit.forward`, `client.create`, `console.close`, `console.open`, `console.settings`, `hardware.detected`, `hardware.download`, `hardware.rtc_bound`, `hardware.rtc_problem`, `hdmi.rate`, `input.rescan`, `input.restart`, `kvm.change`, `kvm.end`, `kvm.macro_delete`, `kvm.macro_run`, `kvm.macro_save`, `kvm.media_delete`, `kvm.media_eject`, `kvm.media_insert`, `kvm.media_upload`, `kvm.release`, `kvm.take`, `power.settings`, `server.stop`, `viewer.kick`

## CC8.1 — Change management: software updates

Signed update packages checked for version, CPU and signature before anything is replaced; health check after the update and automatic roll-back; package-managed installs left to their package manager; security tools installed and updated from the admin page; update checks, the versions viewers report, their downloads and the viewer builds the box fetches audited.

- **Code:** `update.rs`, `update_github.rs`, `api/update.rs`, `viewer_builds.rs`, `netd_tools.rs`, `netd_lynis.rs`
- **Tests:** `failed_releases_are_remembered_once`, `a_bad_release_tag_is_an_error_not_a_panic`, `viewer_updates_leave_an_audit_trail`
- **Security checks:** `dev_build` (Production build (no one-time sign-in codes)); `updates` (Automatic security updates)
- **Audit events:** `lynis.accept`, `lynis.unaccept`, `tools.enable`, `update.apply`, `update.check`, `update.finished`, `update.github`, `update.github.reinstall`, `update.github_settings`, `update.rollback`, `update.rolled_back`, `update.viewer_download`, `update.viewer_fetch`, `update.viewer_version`, `version.installed`

## A1.2 — Backup and recovery

AES-256-GCM encrypted backups (device key and recovery passphrase), scheduled with rotation; staged restore that checks first, keeps the device identity and rolls back on failure; the TPM-sealed device key travels inside the encrypted backup.

- **Code:** `backup_crypt.rs`, `netd_admin/backup.rs`, `netd_admin/restore.rs`, `restore_sync.rs`
- **Tests:** `a_restore_on_hardware_without_a_tpm_unbinds_openly`
- **Security checks:** `backup_recovery` (Backups can be restored on a new device); `backups` (Scheduled backups); `db_flush` (Settings and audit trail saved to the system disk); `os_supported` (The operating system is one TapKVM supports)
- **Audit events:** `backup.create`, `backup.created`, `backup.download`, `backup.restore_applied`, `backup.restore_failed`, `backup.restore_prepare`, `backup.run`, `backup.schedule`, `backup.upload`, `restore.merge`, `restore.sync`

## Access matrix (CC6.1, CC6.3)

210 routes in [ACCESS.md](ACCESS.md), each with the permission that guards it; 110 need an elevated session for every or some changes. Tests fail on a route without a permission check, a changing route without an audit entry, or a stale ACCESS.md (`access_matrix`, `every_change_is_audited`).

## Hardware trust lifecycle (CC6.1, C1.1)

TPM sealing of the device key, fail-closed removal, anti-cloning and the factory reset, and the hardware clock's binding: docs/SECURITY.md "Hardware trust". Events: `security.tpm_bound`, `security.tpm_rebound`, `security.tpm_unbound`, `security.tpm_mismatch` (failed), `hardware.rtc_bound`, `hardware.rtc_problem`, and `system.factory_reset`, written, exported and forwarded before a reset deletes the database (D140).
