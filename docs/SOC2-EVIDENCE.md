# SOC 2 evidence map

Generated from the source by `src/tests/soc2.rs` (DECISIONS.md D135). Do not edit it by hand.
Regenerate: `TAPKVM_REGEN_SOC2=1 cargo test -p tapkvm-server soc2_evidence`.

For each Trust Services criterion that TapKVM addresses, this map shows what TapKVM does and
where (files under `crates/tapkvm-server/src/`). It also shows the tests that pin it and the
audit events it leaves (Logs & audit → Audit trail, hash-chained). The security checks that
watch it on a running device are on Security checks → Checks (`compliance.rs`). This map
connects controls to evidence. It is not an attestation, and a SOC 2 report covers an
organisation, not a product.

## CC6.1 — Logical access: authentication, MFA, sessions, secrets at rest

Passwords use Argon2id, a minimum length and a list of refused passwords. Rate limits apply per address and per user. TOTP has replay protection and recovery codes. If `auth.require_totp` is on, accounts that can make serious changes must use TOTP. Serious actions need elevation, and sessions have idle and absolute limits. A device key encrypts the authenticator secrets, and the TPM seals this key if the device has a TPM.

- **Code:** `auth.rs`, `api/public.rs`, `api/sessions.rs`, `api/mod.rs`, `sessions_cfg.rs`, `secretbox.rs`, `hwtrust/`, `totp.rs`
- **Tests:** `login_errors_and_rate_limit`, `totp_enrol_login_replay_and_disable`, `totp_recovery_codes_are_single_use_and_can_be_regenerated`, `required_authenticator_blocks_serious_changes_until_set_up`, `password_rules_apply_to_new_and_changed_passwords`, `password_rules`, `secrets_round_trip_and_are_bound_to_their_account`, `a_tpm_binds_then_removed_swapped_or_failing_fails_closed`
- **Security checks:**
  - `admin_names`: Administrator names are not the obvious ones
  - `default_passwords`: No Linux account has a default password
  - `dev_build`: Production build (no test switches)
  - `device_key`: Device key for secrets at rest
  - `first_run_file`: First admin password is no longer stored on the device
  - `hotspot_password`: Setup hotspot has its own password
  - `init_password`: First admin password was changed
  - `mfa`: Authenticator (2FA) for everyone who can use the admin page
  - `mfa_control`: Authenticator for everyone who can control the source
  - `mfa_required`: Authenticator required for accounts that can make serious changes
  - `password_length`: Passwords of 12 characters or more
  - `remote_access`: Remote access needs an authenticator
  - `serial_console`: Serial console is off
  - `session_limits`: Sign-ins end in reasonable time
  - `ssh_password`: SSH accepts keys only (no passwords)
  - `ssh_root`: root cannot sign in over SSH with a password
  - `sudo_nopasswd`: sudo asks for a password
  - `terminal`: Web terminal is off
  - `virtual_media`: Virtual media is off
- **Audit events:**
  - `admin_page.locked`, `admin_page.open`, `admin_page.remote_off`, `admin_page.remote_on`, `admin_page.unlocked`
  - `auth.rules`
  - `device.delete`, `device.rename`, `device.reports`, `device.reports_deleted`, `device.revoke`
  - `elevate`, `elevate.drop`
  - `login`, `login.code`, `login.device`, `login.totp_browser_time`, `login.web`
  - `login_code.create`
  - `logout`
  - `pair`, `pair.codes_cancelled`
  - `pairing.create`
  - `password.change`
  - `security.secrets_encrypted`, `security.tpm_bound`, `security.tpm_mismatch`, `security.tpm_rebound`, `security.tpm_stale_blob`, `security.tpm_unbound`
  - `session.app_sign_ins_shortened`, `session.revoke`, `session.revoke_others`, `session.times`
  - `sessions.revoke`
  - `totp.disable`, `totp.enable`, `totp.recovery_code`, `totp.recovery_codes.regenerate`, `totp.reset`

## CC6.2, CC6.3 — Provisioning, role changes, least privilege, access review

There are eight built-in permission groups, and admins can add custom groups. Nobody can grant a permission they do not hold or act on an account with more permissions. If an admin disables or demotes an account, its sessions end. An access review page supports periodic reviews. SSH keys, Linux accounts and the web terminal each have their own permission.

- **Code:** `perm.rs`, `api/users.rs`, `api/access_review.rs`, `netd_admin/users.rs`, `netd_admin/ssh.rs`, `terminal.rs`
- **Tests:** `last_admin_and_self_protection`, `access_matrix`, `every_command_that_changes_the_box_is_roots_and_audited`, `group_changes_from_the_command_line_keep_a_user_manager`
- **Security checks:**
  - `admins`: Few accounts can change security, users or the system
  - `sudo_nopasswd`: sudo asks for a password
  - `terminal`: Web terminal is off
- **Audit events:**
  - `access.review`
  - `cli.refused`
  - `group.create`, `group.delete`, `group.update`
  - `init.create_admin`, `init.reset_admin`
  - `linux.user.create`, `linux.user.delete`, `linux.user.password`, `linux.user.sudo`
  - `ssh.key.add`, `ssh.key.remove`, `ssh.keygen`, `ssh.keys.download`
  - `sshd.settings`
  - `terminal.close`, `terminal.closed`, `terminal.open`, `terminal.policy`, `terminal.refused`, `terminal.settings`, `terminal.shell`
  - `user.access`, `user.create`, `user.delete`, `user.disable`, `user.enable`, `user.note`, `user.password_reset`, `user.role`

## CC6.6 — Boundary protection: network exposure

A firewall change needs a confirmation, or the firewall rolls it back. Every optional way in is off by default (RTSP, MQTT, metrics, plain LAN video, shares, USB, remote access through a Cloudflare tunnel). In the admin page, only an elevated admin with the matching permission can turn one on. Security checks flag the unencrypted links. All other connections use TLS.

- **Code:** `firewall.rs`, `netd_firewall.rs`, `tls.rs`, `tls_server.rs`, `rtsp.rs`, `plain.rs`, `tunnel.rs`, `netd_tunnel.rs`
- **Tests:** `access_matrix`, `the_tunnel_serves_the_apps_api_end_to_end`, `the_admin_page_is_closed_through_the_tunnel_until_it_is_turned_on`, `the_lock_on_the_box_beats_every_administrator`
- **Security checks:**
  - `firewall`: Firewall filters incoming connections
  - `firewall_other`: Other firewall lets TapKVM's ports in
  - `ha_control`: Home Assistant controls TapKVM only over a safe path
  - `remote_access`: Remote access needs an authenticator
  - `rtsp_public`: Home Assistant camera only on the home network
  - `serial_console`: Serial console is off
- **Audit events:**
  - `fail2ban.settings`, `fail2ban.unban`
  - `firewall.change`, `firewall.confirm`, `firewall.undone`
  - `ha.change`, `ha.login.create`, `ha.login.revoke`, `ha.powerpress`, `ha.powerwake`, `ha.recordingoff`, `ha.recordingon`, `ha.rescan`
  - `hotspot.settings`, `hotspot.start`, `hotspot.stop`
  - `metrics.token.create`, `metrics.token.disable`
  - `share.remove`, `share.save`
  - `stream.plain_lan`
  - `tls.ciphers`, `tls.install`, `tls.replaced`, `tls.self_signed`
  - `tunnel.foreign_route`, `tunnel.off`, `tunnel.on`, `tunnel.update`
  - `usb.add`, `usb.remove`
  - `wifi.connect`, `wifi.driver_reload`, `wifi.forget`, `wifi.radio`, `wifi.radio_restart`, `wifi.reconnect`

## CC6.7 — Data in transit and data leaving the device

File downloads, diagnostics bundles, logs and recordings each need their permission. Each download is audited. The plain-text transports are accepted risks with compensating controls (docs/SECURITY.md).

- **Code:** `netd_admin/files.rs`, `diagnose.rs`, `recording.rs`, `api/logs.rs`
- **Tests:** `access_matrix`
- **Security checks:**
  - `ha_control`: Home Assistant controls TapKVM only over a safe path
  - `plain_links`: No unencrypted links to other systems
  - `stream_encrypted`: Video is encrypted in transit
  - `tls`: Encrypted connections with a trusted certificate
- **Audit events:**
  - `diagnostics.download`
  - `file.delete`, `file.download`, `file.mkdir`, `file.rename`, `file.upload`, `file.view`
  - `logs.download`
  - `recording.delete`, `recording.download`, `recording.start`, `recording.stop`, `recording.view`

## CC7.1 — Configuration and vulnerability management

The Security checks page shows the checks and has one-click fixes. TapKVM applies the system hardening again when it drifts. Other controls are Lynis scans, one schema for all settings, scheduled jobs and clock trust. A risky action (a weak password, recordings on a disk that wears, a downgrade) starts only after an admin accepts the stated risk. The acceptance is audited, and an admin can reset it. A new network address, hostname or board gets an audit entry.

- **Code:** `compliance.rs`, `netd_compliance.rs`, `netd_hardening.rs`, `config_schema.rs`, `jobs.rs`, `clock.rs`, `risk.rs`, `addrwatch.rs`, `boxid.rs`
- **Tests:** `offered_fixes_and_accepted_fixes_are_the_same_list`, `device_key_and_hardware_clock_checks`, `acknowledgements_are_kept_only_for_saved_codes_and_their_target`, `a_new_hostname_is_used_without_a_restart`
- **Security checks:**
  - `lynis`: Lynis security scan
  - `os_runtime`: The system provides what TapKVM uses
  - `os_supported`: The operating system is one TapKVM supports
  - `reboot_needed`: Running the newest kernel
  - `self_update`: TapKVM installs its own updates
  - `services_current`: Services use current libraries
  - `updates`: Automatic security updates
- **Audit events:**
  - `automation.set`
  - `clock.set`, `clock.settings`, `clock.sync`
  - `compliance.fix`, `compliance.fix.result`
  - `db.flush`, `db.lost`, `db.migrated`, `db.recovered`, `db.repaired`, `db.restored`
  - `hardening.reapply`
  - `job.run`, `job.schedule`
  - `listbugs.check`
  - `needrestart.mode`, `needrestart.restart`
  - `risk.accepted`, `risk.reset`
  - `settings.change`
  - `storage.change`
  - `system.address_changed`, `system.auto_reboot`, `system.auto_reboot_refused`, `system.board`, `system.boot_config`, `system.factory_reset`, `system.folder_not_writable`, `system.hostname_changed`, `system.module`, `system.reboot`, `system.restart`, `system.restart_missed`, `system.restart_notice`, `system.restart_postponed`, `system.restart_stopped`, `system.updates_checked`, `system.updates_end`, `system.updates_missed`, `system.updates_refused`, `system.updates_run`, `system.updates_slow`, `system.updates_start`, `system.writable_paths`

## CC7.2 — Monitoring and anomaly detection

The audit trail is hash-chained, with verification and forwarding. Alerts tell admins about problems. An hourly health check includes the TPM and the hardware clock. Control of the source (keyboard, power, console, input) is audited, and so are server stops and board restarts. When the card runs in another board, the power pins stay off until an admin confirms them, and both events are audited.

- **Code:** `db/logs.rs`, `audit_forward.rs`, `alerts.rs`, `health.rs`, `monitor.rs`, `kvm/`, `power.rs`, `console.rs`
- **Tests:** `every_change_is_audited`, `reads_clocks_from_sysfs_boot_clock_first`, `a_new_board_is_noticed_once_and_says_what_to_check`, `power_pins_wait_for_a_confirmation_on_another_board`, `the_page_shows_the_list_and_only_a_settings_manager_tests_again`, `the_details_of_a_viewer_need_elevation_and_leave_an_audit_entry`, `details_and_reports_come_through_the_tunnel`, `false_and_fast_reports_do_not_count`
- **Security checks:**
  - `audit_chain`: Audit trail intact
  - `clock`: Clock synchronised
  - `db_flush`: Settings and audit trail saved to the system disk
  - `journal`: System log survives reboots
  - `rtc`: Hardware clock
- **Audit events:**
  - `alerts.change`, `alerts.test`
  - `audit.download`, `audit.forward`, `audit.pruned`
  - `client.create`
  - `console.close`, `console.open`, `console.settings`
  - `hardware.added`, `hardware.board_changed`, `hardware.detected`, `hardware.download`, `hardware.encoder_test`, `hardware.forgotten`, `hardware.removed`, `hardware.rtc_bound`, `hardware.rtc_problem`
  - `hdmi.rate`
  - `input.rescan`, `input.restart`
  - `kvm.adapter_speed`, `kvm.change`, `kvm.end`, `kvm.firmware_bootsel`, `kvm.firmware_update`, `kvm.macro_delete`, `kvm.macro_run`, `kvm.macro_save`, `kvm.media_delete`, `kvm.media_eject`, `kvm.media_insert`, `kvm.media_upload`, `kvm.release`, `kvm.take`
  - `power.force_off`, `power.pins_confirmed`, `power.press`, `power.reset`, `power.settings`, `power.wake`
  - `server.stop`
  - `viewer.details`, `viewer.kick`

## CC8.1 — Change management: software updates

Update packages are signed. TapKVM checks the version, CPU and signature before it replaces anything. After the update, a health check runs, and if it fails, the update rolls back automatically, with an audit entry and an alert. Signed releases install by themselves at night, unless an admin turned that off. After an update of a .deb or .rpm install, the package manager gets the signed package of the same version (`update.package_record`). Update checks, the installation of the security tools, the versions that viewers report, viewer downloads and the viewer builds that the box gets are audited.

- **Code:** `update.rs`, `update_github.rs`, `auto_update.rs`, `api/update.rs`, `viewer_builds.rs`, `netd_tools.rs`, `netd_lynis.rs`
- **Tests:** `failed_releases_are_remembered_once`, `a_bad_release_tag_is_an_error_not_a_panic`, `it_installs_only_at_night_when_nothing_would_be_interrupted`, `it_never_installs_when_off_on_hold_or_after_a_failure`, `viewer_updates_leave_an_audit_trail`, `an_update_that_went_back_or_failed_is_audited_and_alerts`, `a_killed_update_job_gets_an_end_and_the_next_update_starts`, `the_last_release_can_use_the_database_of_this_version`, `an_older_database_gets_the_tables_of_a_new_one`, `a_step_that_fails_leaves_the_database_as_it_was`, `each_format_of_the_database_has_its_own_number`
- **Security checks:**
  - `dev_build`: Production build (no test switches)
  - `self_update`: TapKVM installs its own updates
  - `updates`: Automatic security updates
- **Audit events:**
  - `lynis.accept`, `lynis.report_delete`, `lynis.unaccept`
  - `tools.enable`, `tools.remove`
  - `update.apply`, `update.check`, `update.finished`, `update.github`, `update.github.reinstall`, `update.github_settings`, `update.package_record`, `update.rollback`, `update.rolled_back`, `update.viewer_download`, `update.viewer_fetch`, `update.viewer_version`
  - `version.installed`

## A1.2 — Backup and recovery

Backups use AES-256-GCM encryption with the device key and the recovery passphrase, and carry the TPM-sealed device key. Backups run on a schedule with rotation. A restore is staged: it checks first, keeps the device identity and rolls back on failure. The database is saved with a checksum and keeps the save before it. An hourly check writes a damaged save again. At the start, TapKVM uses the older save or a new certificate if a file is damaged, and tells the administrators.

- **Code:** `db/mod.rs`, `db/migrate.rs`, `db/persistence.rs`, `tls.rs`, `backup_crypt.rs`, `netd_admin/backup.rs`, `netd_admin/restore.rs`, `restore_sync.rs`
- **Tests:** `a_restore_on_hardware_without_a_tpm_unbinds_openly`, `a_backup_is_checked_and_described_before_anything_changes`, `a_backup_that_is_wrong_in_any_way_is_refused_and_nothing_stays_staged`, `a_restore_whose_service_does_not_come_back_is_rolled_back`, `a_restore_never_opens_the_admin_page_to_the_internet`, `accounts_kept_in_a_restore_keep_their_own_groups`, `damaged_database_files_fall_back_and_are_kept`, `random_power_cuts_never_lose_more_than_the_interrupted_save`, `a_start_with_an_older_save_or_with_none_is_audited`, `a_save_that_changes_on_the_disk_is_found_and_written_again`, `the_read_test_shows_on_the_health_page`, `a_damaged_certificate_or_key_is_replaced_at_the_start`, `errors_of_the_start_reach_the_bell`
- **Security checks:**
  - `backup_recovery`: Backups can be restored on a new device
  - `backups`: Scheduled backups
  - `db_flush`: Settings and audit trail saved to the system disk
  - `health`: Storage and system health
  - `os_supported`: The operating system is one TapKVM supports
  - `setup_hotspot`: Setup hotspot (way back in without a network)
- **Audit events:**
  - `backup.accounts_changed`, `backup.create`, `backup.created`, `backup.delete`, `backup.download`, `backup.recovery_removed`, `backup.recovery_set`, `backup.restore`, `backup.restore_applied`, `backup.restore_failed`, `backup.restore_prepare`, `backup.run`, `backup.schedule`, `backup.upload`
  - `db.flush`, `db.lost`, `db.migrated`, `db.recovered`, `db.repaired`, `db.restored`
  - `restore.merge`, `restore.sync`
  - `tls.ciphers`, `tls.install`, `tls.replaced`, `tls.self_signed`

## Access matrix (CC6.1, CC6.3)

[ACCESS.md](ACCESS.md) lists 222 routes, each with the permission that guards it. 119 of them need an elevated session for all changes or for some changes. Tests fail on a route without a permission check, a changing route without an audit entry, or a stale ACCESS.md (`access_matrix`, `every_change_is_audited`).

## Command line (CC6.1, CC6.3, CC7.2)

Each command that changes the box needs root and leaves an audit entry. The actor of the entry is `cli(root)`, with the name of the person when they used `sudo`. The control socket refuses such a command from any other account, also from the account of the server, and records the refusal (`cli.refused`). Tests fail on a new command that is not in this table and does not only read (`every_command_that_changes_the_box_is_roots_and_audited`).

| Command | Audit events |
|---|---|
| `init` | `init.create_admin`, `init.reset_admin`, `user.role` |
| `system-updates-run` | `system.updates_run` |
| `factory-reset --yes` | `system.factory_reset` |
| `hardware forget rtc` | `hardware.forgotten` |
| `board set auto` | `system.board` |
| `board boot-config --apply` | `system.boot_config` |
| `writable-paths --install` | `system.writable_paths` |
| `admin user add x` | `user.create` |
| `admin user del x` | `user.delete` |
| `admin user passwd x` | `user.password_reset`, `user.enable` |
| `admin user role x viewer` | `user.role` |
| `admin user groups x Viewers` | `user.access` |
| `admin user disable x` | `user.disable` |
| `admin user enable x` | `user.enable` |
| `admin user logout x` | `sessions.revoke` |
| `admin totp reset x` | `totp.reset` |
| `admin device revoke 1` | `device.revoke` |
| `admin pair x` | `pairing.create` |
| `admin login-code` | `login_code.create` |
| `admin tunnel off` | `tunnel.off` |
| `admin radio bluetooth off` | `wifi.radio` |
| `admin radio wifi off` | `wifi.radio` |
| `admin tunnel page-off` | `admin_page.locked` |
| `admin tunnel page-on` | `admin_page.unlocked` |
| `admin firewall on` | `firewall.change`, `firewall.confirm` |
| `admin firewall off` | `firewall.change`, `firewall.confirm` |
| `admin firewall allow 8080` | `firewall.change`, `firewall.confirm` |
| `admin firewall deny 8080` | `firewall.change`, `firewall.confirm` |
| `admin power wake` | `power.wake` |
| `admin power press` | `power.press` |
| `admin power force-off` | `power.force_off` |
| `admin power reset` | `power.reset` |
| `admin power confirm-pins` | `power.pins_confirmed` |
| `admin kvm macro-set x /dev/null` | `kvm.macro_save` |
| `admin kvm macro-rm x` | `kvm.macro_delete` |
| `admin kvm firmware --update` | `kvm.firmware_update` |
| `admin kvm firmware --github` | `kvm.firmware_update` |
| `admin kvm firmware --bootsel` | `kvm.firmware_bootsel` |
| `admin kvm media-insert x.iso` | `kvm.media_insert` |
| `admin kvm media-eject` | `kvm.media_eject` |
| `admin flush` | `db.flush` |
| `admin settings set quality.auto 0` | `settings.change` |
| `admin config commit` | `settings.change` |
| `admin tools enable` | `tools.enable` |
| `admin terminal allow` | `terminal.policy` |
| `admin terminal deny` | `terminal.policy` |
| `admin updates schedule monthly` | `job.schedule` |
| `admin updates run` | `job.run`, `system.updates_start`, `system.updates_end` |
| `admin updates restart` | `system.reboot` |
| `admin updates postpone` | `system.restart_postponed` |
| `admin update apply x` | `update.apply` |
| `admin update rollback` | `update.rollback` |
| `admin update sync-package` | `update.package_record` |

## Hardware trust lifecycle (CC6.1, C1.1)

TPM sealing of the device key, fail-closed removal, anti-cloning and the factory reset, and the hardware clock's binding: docs/SECURITY.md "Hardware trust". Events: `security.tpm_bound`, `security.tpm_rebound`, `security.tpm_unbound`, `security.tpm_mismatch` (failed), `hardware.rtc_bound`, `hardware.rtc_problem`, and `system.factory_reset`, written, exported and forwarded before a reset deletes the database (D140).
