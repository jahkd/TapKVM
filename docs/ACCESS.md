# Access matrix

Generated from the source by `src/tests/access.rs` (DECISIONS.md D60). Do not edit it by hand.
Regenerate: `TAPKVM_REGEN_ACCESS=1 cargo test -p tapkvm-server access_matrix`.

*Permission*: what the caller needs (several = depending on what is changed). *Elevated*: the web
session must also be elevated (password or authenticator again, D30). On top of this, nobody can
grant a permission they do not hold or act on an account with more permissions (D60).

*Also checks*: permissions that change what the route shows or allows, without guarding it.

| Method | Path | Permission | Elevated | Also checks | Handler |
|---|---|---|---|---|---|
| GET | `/api/access-review` | audit.view | yes | users.view | `access_review` |
| GET | `/api/admin-page` | any signed-in session |  | security.manage | `admin_page_get` |
| POST | `/api/admin-page` | security.manage | yes |  | `admin_page_set` |
| POST | `/api/admin-page/open` | any signed-in session |  |  | `admin_page_open` |
| GET | `/api/alerts` | settings.view |  |  | `alerts_get` |
| POST | `/api/alerts` | settings.manage | yes |  | `alerts_set` |
| POST | `/api/alerts/test` | settings.manage |  |  | `alerts_test` |
| GET | `/api/audit` | audit.view |  |  | `audit_list` |
| GET | `/api/audit/download` | audit.view |  |  | `audit_download` |
| GET | `/api/audit/forward` | settings.view |  |  | `audit_forward_get` |
| POST | `/api/audit/forward` | security.manage | yes |  | `audit_forward_set` |
| GET | `/api/audit/verify` | audit.view |  |  | `audit_verify` |
| GET | `/api/automations` | settings.view |  |  | `automations_get` |
| POST | `/api/automations/{id}` | settings.manage, security.manage | for some changes |  | `automation_set` |
| POST | `/api/backup/run` | system.manage | yes |  | `backup_run` |
| POST | `/api/backup/schedule` | settings.manage | yes |  | `backup_schedule` |
| GET | `/api/backups` | settings.view |  |  | `backups_list` |
| POST | `/api/backups` | system.manage | yes |  | `backups_create` |
| POST | `/api/backups/delete` | system.manage | yes |  | `backups_delete` |
| GET | `/api/backups/download` | system.manage | yes |  | `backups_download` |
| POST | `/api/backups/recovery` | security.manage | yes |  | `backups_recovery` |
| POST | `/api/backups/restore` | system.manage | yes |  | `backups_restore` |
| POST | `/api/backups/restore/apply` | system.manage | yes |  | `backups_restore_apply` |
| POST | `/api/backups/upload` | system.manage | yes |  | `backups_upload` |
| GET | `/api/capabilities` | dashboard.view |  |  | `capabilities_get` |
| GET | `/api/client/builds` | settings.view |  |  | `client_builds` |
| GET | `/api/client/download/{platform}` | any signed-in session |  |  | `client_download` |
| GET | `/api/client/update` | any signed-in session |  |  | `client_update` |
| POST | `/api/clients` | users.manage |  |  | `create_client` |
| GET | `/api/clock` | settings.view |  |  | `clock_get` |
| POST | `/api/clock/set` | settings.manage | yes |  | `clock_set` |
| POST | `/api/clock/settings` | settings.manage | yes |  | `clock_settings` |
| POST | `/api/clock/sync` | settings.manage |  |  | `clock_sync` |
| GET | `/api/compliance` | compliance.view |  |  | `compliance_get` |
| POST | `/api/compliance/fix` | compliance.fix | yes |  | `compliance_fix` |
| GET | `/api/compliance/lynis` | compliance.view |  |  | `lynis_page` |
| POST | `/api/compliance/lynis` | compliance.fix | yes |  | `lynis_accept` |
| GET | `/api/connected` | dashboard.view |  | network.manage | `connected_get` |
| GET | `/api/console` | settings.view |  |  | `console_get` |
| POST | `/api/console` | security.manage | yes |  | `console_set` |
| POST | `/api/console/token` | console.use | yes |  | `console_token` |
| GET | `/api/console/ws` | public: serial console. The first message must be a single-use console token (issued only to elevated users with console.use), checked in console.rs |  |  | `console_ws` |
| GET | `/api/devices` | users.view |  |  | `list_devices` |
| DELETE | `/api/devices/{id}` | devices.manage |  |  | `delete_device` |
| POST | `/api/devices/{id}/rename` | devices.manage |  |  | `rename_device` |
| POST | `/api/devices/{id}/reports` | users.view | yes |  | `device_reports` |
| POST | `/api/devices/{id}/revoke` | devices.manage |  |  | `revoke_device` |
| POST | `/api/elevate` | any signed-in session |  |  | `elevate` |
| POST | `/api/elevate/drop` | any signed-in session |  |  | `elevate_drop` |
| GET | `/api/events` | logs.view |  |  | `events` |
| GET | `/api/events/download` | logs.view |  |  | `events_download` |
| GET | `/api/events/live` | logs.view |  |  | `events_live` |
| GET | `/api/fail2ban` | compliance.view |  |  | `fail2ban_get` |
| POST | `/api/fail2ban/settings` | security.manage | yes |  | `fail2ban_settings` |
| POST | `/api/fail2ban/unban` | security.manage | yes |  | `fail2ban_unban` |
| POST | `/api/files/delete` | files.write | yes |  | `files_delete` |
| GET | `/api/files/download` | files.read | yes |  | `files_download` |
| GET | `/api/files/list` | files.read | yes |  | `files_list` |
| POST | `/api/files/mkdir` | files.write | yes |  | `files_mkdir` |
| POST | `/api/files/rename` | files.write | yes |  | `files_rename` |
| POST | `/api/files/upload` | files.write | yes |  | `files_upload` |
| GET | `/api/files/view` | files.read | yes |  | `files_view` |
| GET | `/api/firewall` | settings.view, security.manage | for some changes |  | `firewall_get` |
| POST | `/api/firewall` | security.manage | yes |  | `firewall_set` |
| POST | `/api/firewall/confirm` | security.manage, compliance.fix | yes |  | `firewall_confirm` |
| POST | `/api/groups` | users.manage | yes |  | `group_create` |
| DELETE | `/api/groups/{id}` | users.manage | yes |  | `group_delete` |
| POST | `/api/groups/{id}` | users.manage | yes |  | `group_update` |
| GET | `/api/ha` | settings.view |  |  | `ha_get` |
| POST | `/api/ha` | security.manage | yes |  | `ha_set` |
| POST | `/api/ha/logins` | security.manage | yes |  | `ha_login_create` |
| DELETE | `/api/ha/logins/{id}` | security.manage | yes |  | `ha_login_delete` |
| GET | `/api/hardware-trust` | dashboard.view |  |  | `hardware_trust_get` |
| GET | `/api/health` | dashboard.view |  |  | `health_get` |
| POST | `/api/hotspot` | network.manage | yes |  | `hotspot_set` |
| POST | `/api/hotspot/start` | network.manage | yes |  | `hotspot_start` |
| POST | `/api/hotspot/stop` | network.manage | yes |  | `hotspot_stop` |
| GET | `/api/info` | public: server name and protocol version for apps, but no version number (A7) |  |  | `info_h` |
| POST | `/api/input/rescan` | input.control |  |  | `input_rescan` |
| POST | `/api/input/restart` | input.control |  |  | `input_restart` |
| GET | `/api/jobs` | settings.view |  |  | `jobs_get` |
| GET | `/api/jobs/system_updates` | settings.view |  |  | `updates_get` |
| POST | `/api/jobs/system_updates` | system.manage | yes |  | `updates_set` |
| GET | `/api/jobs/system_updates/log` | settings.view |  |  | `updates_log` |
| POST | `/api/jobs/system_updates/postpone` | kvm.control, system.manage | for some changes |  | `updates_postpone` |
| POST | `/api/jobs/system_updates/restart` | system.manage | yes |  | `updates_restart` |
| POST | `/api/jobs/system_updates/run` | system.manage | yes |  | `updates_run` |
| POST | `/api/jobs/{id}` | settings.manage, system.manage, security.manage | for some changes |  | `job_set` |
| POST | `/api/jobs/{id}/run` | settings.view |  |  | `job_run` |
| GET | `/api/kvm` | settings.view |  |  | `kvm_get` |
| POST | `/api/kvm` | security.manage | yes |  | `kvm_set` |
| POST | `/api/kvm/firmware` | security.manage | yes |  | `kvm_firmware` |
| GET | `/api/kvm/macros` | kvm.control |  | security.manage | `kvm_macros` |
| POST | `/api/kvm/macros` | security.manage | yes |  | `kvm_macro_save` |
| DELETE | `/api/kvm/macros/{name}` | security.manage | yes |  | `kvm_macro_delete` |
| GET | `/api/kvm/media` | kvm.media |  |  | `kvm_media_get` |
| POST | `/api/kvm/media/eject` | kvm.media |  |  | `kvm_media_eject` |
| DELETE | `/api/kvm/media/images/{name}` | kvm.media | yes |  | `kvm_media_delete` |
| POST | `/api/kvm/media/insert` | kvm.media | yes |  | `kvm_media_insert` |
| POST | `/api/kvm/media/upload` | kvm.media | yes |  | `kvm_media_upload` |
| POST | `/api/kvm/release` | kvm.control |  |  | `kvm_release` |
| POST | `/api/kvm/speed` | security.manage | yes |  | `kvm_speed` |
| POST | `/api/kvm/test` | security.manage | yes |  | `kvm_test` |
| POST | `/api/linux-users` | ssh.manage | yes |  | `linux_user_create` |
| POST | `/api/linux-users/delete` | ssh.manage | yes |  | `linux_user_delete` |
| POST | `/api/linux-users/password` | ssh.manage | yes |  | `linux_user_password` |
| POST | `/api/linux-users/sudo` | ssh.manage | yes |  | `linux_user_sudo` |
| GET | `/api/listbugs` | settings.view |  |  | `listbugs_get` |
| POST | `/api/listbugs` | system.manage | yes |  | `listbugs_check` |
| POST | `/api/login` | public: sign-in, rate-limited per address and username |  |  | `login` |
| POST | `/api/login/code` | public: one-time code from `tapkvm-server admin login-code` (root only, D50, D188) |  |  | `login_code` |
| POST | `/api/logout` | any signed-in session |  |  | `logout` |
| GET | `/api/lynis` | compliance.view |  |  | `lynis_page` |
| DELETE | `/api/lynis/reports/{id}` | compliance.fix | yes |  | `lynis_delete` |
| POST | `/api/me/password` | any signed-in session |  |  | `change_own_password` |
| POST | `/api/me/totp/disable` | your own account (admin-page sign-in) | for some changes |  | `totp_disable` |
| POST | `/api/me/totp/enable` | your own account (admin-page sign-in) | for some changes |  | `totp_enable` |
| POST | `/api/me/totp/recovery-codes` | your own account (admin-page sign-in) | for some changes |  | `totp_recovery_codes` |
| POST | `/api/me/totp/setup` | your own account (admin-page sign-in) | for some changes |  | `totp_setup` |
| POST | `/api/metrics/token` | security.manage | yes |  | `metrics_token` |
| GET | `/api/needrestart` | dashboard.view |  |  | `needrestart_get` |
| POST | `/api/needrestart/mode` | system.manage | yes |  | `needrestart_mode` |
| POST | `/api/needrestart/restart` | system.manage | yes |  | `needrestart_restart` |
| POST | `/api/network/radio` | network.manage | yes |  | `radio_set` |
| GET | `/api/notices` | your own account (admin-page sign-in) |  |  | `notices_get` |
| POST | `/api/notices/dismiss` | your own account (admin-page sign-in) |  |  | `notices_dismiss` |
| POST | `/api/notices/read` | your own account (admin-page sign-in) |  |  | `notices_read` |
| POST | `/api/pair` | public: redeem a 10-minute pairing code, rate-limited |  |  | `pair` |
| GET | `/api/perms` | users.view |  |  | `perms_catalogue` |
| GET | `/api/power` | power.control, settings.view |  | security.manage | `power_get` |
| POST | `/api/power` | security.manage | yes |  | `power_set` |
| POST | `/api/power/action` | power.control | for some changes |  | `power_action` |
| GET | `/api/power/gpio` | security.manage | yes |  | `power_gpio` |
| POST | `/api/power/test-led` | security.manage | yes |  | `power_test_led` |
| GET | `/api/recording` | dashboard.view |  |  | `recording_status` |
| POST | `/api/recording/delete` | recording.manage |  |  | `recording_delete` |
| GET | `/api/recording/download` | recording.manage |  |  | `recording_download` |
| POST | `/api/recording/start` | recording.manage |  |  | `recording_start` |
| POST | `/api/recording/stop` | recording.manage |  |  | `recording_stop` |
| GET | `/api/recording/view` | recording.manage |  |  | `recording_view` |
| GET | `/api/risk` | settings.view |  |  | `risk_list` |
| POST | `/api/risk/reset` | settings.manage | yes |  | `risk_reset` |
| GET | `/api/session` | any signed-in session |  |  | `session_h` |
| GET | `/api/session-times` | settings.view |  |  | `session_times_get` |
| POST | `/api/session-times` | security.manage | yes |  | `session_times_set` |
| POST | `/api/session/stream-token` | preview.view |  |  | `stream_token` |
| GET | `/api/sessions` | your own account (admin-page sign-in) |  | users.view | `sessions_list` |
| POST | `/api/sessions/revoke` | devices.manage, users.manage | for some changes |  | `sessions_revoke` |
| POST | `/api/sessions/revoke-others` | your own account (admin-page sign-in) |  |  | `sessions_revoke_others` |
| GET | `/api/settings` | settings.view |  |  | `get_settings` |
| POST | `/api/settings` | settings.manage |  |  | `set_settings` |
| POST | `/api/setup/connect` | setup hotspot only (network access is checked) |  |  | `connect` |
| POST | `/api/setup/scan` | setup hotspot only (network access is checked) |  |  | `scan` |
| GET | `/api/setup/status` | setup hotspot only (network access is checked) |  | dashboard.view | `status` |
| GET | `/api/shares` | settings.view |  |  | `shares_get` |
| POST | `/api/shares` | system.manage | yes |  | `share_save` |
| DELETE | `/api/shares/{name}` | system.manage | yes |  | `share_delete` |
| GET | `/api/sign-in-rules` | settings.view |  |  | `sign_in_rules_get` |
| POST | `/api/sign-in-rules` | security.manage | yes |  | `sign_in_rules_set` |
| POST | `/api/ssh/keygen` | ssh.manage | yes |  | `ssh_keygen` |
| GET | `/api/ssh/keys` | ssh.manage | yes |  | `ssh_keys` |
| POST | `/api/ssh/keys` | ssh.manage | yes |  | `ssh_key_add` |
| POST | `/api/ssh/keys/delete` | ssh.manage | yes |  | `ssh_key_delete` |
| GET | `/api/ssh/keys/download` | ssh.manage | yes |  | `ssh_keys_download` |
| POST | `/api/ssh/settings` | ssh.manage | yes |  | `ssh_settings` |
| GET | `/api/ssh/users` | ssh.manage | yes |  | `ssh_users` |
| GET | `/api/status` | your own account (admin-page sign-in) |  | dashboard.view | `status` |
| GET | `/api/storage` | settings.view |  |  | `storage_get` |
| POST | `/api/storage` | settings.manage, system.manage | for some changes |  | `storage_set` |
| GET | `/api/storage/locations` | settings.view, recording.manage |  |  | `storage_locations` |
| GET | `/api/stream` | public: stream. The first message must be a valid token, checked in stream.rs |  |  | `ws_upgrade` |
| GET | `/api/stream/plain` | settings.view |  |  | `plain_get` |
| POST | `/api/stream/plain` | security.manage | yes |  | `plain_set` |
| POST | `/api/stream/plain-token` | stream.view |  |  | `plain_token` |
| GET | `/api/system/diagnostics` | logs.view | yes |  | `diagnostics` |
| GET | `/api/system/encoders` | dashboard.view |  |  | `encoders_get` |
| POST | `/api/system/encoders/test` | settings.manage |  |  | `encoders_test` |
| POST | `/api/system/flush` | settings.manage |  |  | `flush_db` |
| GET | `/api/system/hardware` | dashboard.view |  |  | `hardware_get` |
| GET | `/api/system/hardware/download` | dashboard.view |  |  | `hardware_download` |
| GET | `/api/system/modules` | settings.view |  |  | `modules_get` |
| POST | `/api/system/modules` | system.manage | yes |  | `modules_set` |
| GET | `/api/system/packages` | settings.view |  |  | `packages_get` |
| POST | `/api/system/reboot` | system.manage | yes |  | `reboot` |
| POST | `/api/system/restart` | system.manage | yes |  | `restart` |
| POST | `/api/system/restore` | system.manage | yes |  | `restore` |
| GET | `/api/system/stats` | dashboard.view |  |  | `system_stats` |
| POST | `/api/system/tls` | security.manage | yes |  | `tls_upload` |
| POST | `/api/system/tls/self-signed` | security.manage | yes |  | `tls_self_signed` |
| GET | `/api/terminal` | settings.view |  |  | `terminal_get` |
| POST | `/api/terminal` | security.manage | yes |  | `terminal_set` |
| POST | `/api/terminal/token` | terminal.use | yes |  | `terminal_token` |
| GET | `/api/terminal/ws` | public: web terminal. The first message must be a single-use terminal token (issued only to elevated users with terminal.use), checked in terminal.rs |  |  | `terminal_ws` |
| GET | `/api/tls/ciphers` | settings.view |  |  | `tls_ciphers_get` |
| POST | `/api/tls/ciphers` | security.manage | yes |  | `tls_ciphers_set` |
| GET | `/api/tools` | dashboard.view |  |  | `tools_get` |
| POST | `/api/tools/remove` | security.manage, system.manage | yes |  | `tool_remove` |
| GET | `/api/tunnel` | settings.view, security.manage | for some changes |  | `tunnel_get` |
| POST | `/api/tunnel` | security.manage | yes |  | `tunnel_set` |
| POST | `/api/tunnel/update` | security.manage | yes |  | `tunnel_update` |
| GET | `/api/update` | settings.view, system.manage | for some changes |  | `update_status` |
| POST | `/api/update` | system.manage | yes |  | `update_apply` |
| GET | `/api/update/github` | settings.view, system.manage | for some changes |  | `update_github_check` |
| POST | `/api/update/github` | system.manage | yes |  | `update_github_install` |
| POST | `/api/update/github/settings` | system.manage | yes |  | `update_github_settings` |
| POST | `/api/update/rollback` | system.manage | yes |  | `update_rollback` |
| GET | `/api/usb` | settings.view |  |  | `usb_get` |
| POST | `/api/usb` | system.manage | yes |  | `usb_add` |
| DELETE | `/api/usb/{id}` | system.manage | yes |  | `usb_remove` |
| GET | `/api/users` | users.view |  |  | `list_users` |
| POST | `/api/users` | users.manage | for some changes |  | `create_user` |
| DELETE | `/api/users/{id}` | users.manage | for some changes |  | `delete_user` |
| POST | `/api/users/{id}` | users.manage | for some changes |  | `update_user` |
| POST | `/api/users/{id}/pairing` | devices.manage, users.manage | for some changes |  | `new_pairing` |
| GET | `/api/viewers` | users.view |  |  | `viewers` |
| POST | `/api/viewers/{id}/details` | users.view | yes |  | `viewer_details` |
| POST | `/api/viewers/{id}/kick` | devices.manage |  |  | `kick_viewer` |
| GET | `/api/wifi` | settings.view |  |  | `wifi_status` |
| POST | `/api/wifi/connect` | network.manage | yes |  | `wifi_connect` |
| POST | `/api/wifi/forget` | network.manage | yes |  | `wifi_forget` |
| POST | `/api/wifi/scan` | network.manage | yes |  | `wifi_scan` |
| GET | `/metrics` | settings.view |  |  | `metrics` |

## Built-in groups

An administrator can make more groups. *Elevated*: see above.

| Permission | What it allows | Elevated | Viewer | Operator | Auditor | Administrator | Security officer | User manager | System administrator | App operator |
|---|---|---|---|---|---|---|---|---|---|---|
| stream.view | Watch the stream in the apps |  | yes | yes |  | yes |  | yes |  | yes |
| preview.view | Live preview in the admin page |  |  | yes |  | yes |  |  |  |  |
| dashboard.view | Dashboard and device status |  |  | yes | yes | yes | yes | yes | yes |  |
| kvm.control | Remote keyboard and mouse (take control) |  |  | yes |  | yes |  |  |  | yes |
| kvm.media | Virtual media: show disk images to the source as a USB drive (it can boot from them) |  |  |  |  | yes |  |  | yes |  |
| input.control | Rescan or restart the HDMI input |  |  | yes |  | yes |  |  | yes |  |
| power.control | Power: wake the source and press its power and reset buttons |  |  | yes |  | yes |  |  | yes |  |
| console.use | Serial console of the source (its text console: boot messages, login) | yes |  |  |  | yes |  |  | yes |  |
| recording.manage | Start, stop, download and delete recordings |  |  | yes |  | yes |  |  |  |  |
| users.view | See users, devices, who is watching, and the stream reports of their devices |  |  |  | yes | yes | yes | yes |  |  |
| users.manage | Add, change and remove users and groups |  |  |  |  | yes |  | yes |  |  |
| devices.manage | Pair, rename and revoke devices, end sessions, kick viewers |  |  |  |  | yes |  | yes |  |  |
| settings.view | See settings |  |  |  | yes | yes | yes |  | yes |  |
| settings.manage | Change quality, audio, HDMI mode, time, alerts, backups |  |  |  |  | yes |  |  | yes |  |
| network.manage | Change Wi-Fi and the setup hotspot | yes |  |  |  | yes |  |  | yes |  |
| security.manage | Certificates and encryption, sign-in rules, firewall, remote access, remote control and its adapter, web terminal on/off, Home Assistant logins, metrics token | yes |  |  |  | yes | yes |  |  |  |
| system.manage | Reboot, restart, updates of TapKVM and the system, network shares, USB drives, backup and restore | yes |  |  |  | yes |  |  | yes |  |
| files.read | Browse and download files on the device | yes |  |  |  | yes |  |  | yes |  |
| files.write | Upload, rename and delete files on the device | yes |  |  |  | yes |  |  | yes |  |
| ssh.manage | SSH keys, SSH settings and Linux accounts | yes |  |  |  | yes |  |  | yes |  |
| terminal.use | Web terminal: a shell on the device (root-equivalent) | yes |  |  |  | yes |  |  | yes |  |
| logs.view | Read the event log and diagnostics |  |  | yes | yes | yes | yes |  | yes |  |
| audit.view | Read and download the audit trail and the access review |  |  |  | yes | yes | yes |  |  |  |
| compliance.view | See security checks (compliance page) |  |  |  | yes | yes | yes |  |  |  |
| compliance.fix | Run security scans and apply fixes | yes |  |  |  | yes | yes |  |  |  |

## Checked outside the REST API

| Permission | Where |
|---|---|
| stream.view | app streams: on sign-in and every few seconds while connected (`stream.rs`) |
| preview.view | admin-page live preview stream (`stream.rs`) |
| kvm.control | taking remote control over the stream connection (`stream.rs`, `kvm/mod.rs`) |
| system.manage | postponing the restart after system updates over the stream connection. `kvm.control` may do it too (`stream.rs`, `os_updates/restart.rs`) |
| power.control | waking the source or pressing its power button over the stream connection (`stream.rs`) |
| settings.manage | choosing the quality level over the stream connection (`tune.rs`) |

The setup hotspot's routes answer only while the hotspot is running. The command line
(`tapkvm-server admin …`) talks to the server over a local socket.
Only root can change something there. The account of the server can only read.
