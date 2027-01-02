# TapKVM operation

## Daily use

| Task | Where |
|---|---|
| See input / stream / viewers / power / storage | Dashboard (the admin page) |
| Watch in the browser (admins) | Live preview |
| Add a client device (the TapKVM app) | Clients & users → Add client (password + pairing code / QR) |
| Kick a viewer, revoke a device | Dashboard → Connected viewers (kick). Clients & users → Devices (revoke) |
| Change quality behaviour | Settings → Video & audio → Video quality (automatic by default, D17) |
| Logs (complete), audit trail | Logs & audit (live, search, download) |
| SSH keys, Linux users, files, backup, update | System / Files (needs elevation, D30) |

## The admin CLI (on the Pi, over SSH)

User and access commands (add, delete, password, role, groups, enable/disable, authenticator reset) need root, like other security changes (G15). Pairing codes, firewall changes and `tunnel off` also need root (D175).

```bash
sudo tapkvm-server admin --help
sudo tapkvm-server admin status                 # server, input, video, audio, viewers, last flush, audit chain
sudo tapkvm-server admin user list
sudo tapkvm-server admin user add alice --role admin        # prints a random password once
sudo tapkvm-server admin user passwd alice                  # new random password, signs out everywhere
sudo tapkvm-server admin user role alice viewer
sudo tapkvm-server admin user groups alice operator,viewer  # set her groups (names in any letter case, or ids); extra permissions stay
sudo tapkvm-server admin user disable bob | enable bob | logout bob
sudo tapkvm-server admin totp status alice
sudo tapkvm-server admin totp reset alice                   # lost authenticator
sudo tapkvm-server admin device list | device revoke 7 | device reports 7
sudo tapkvm-server admin pair living-room-tv                # 6-digit code + QR in the terminal
sudo tapkvm-server admin kvm status                         # what plays keyboard/mouse, is it ready, serial ports present
sudo tapkvm-server admin kvm test                           # ask an external adapter whether it is there (D72)
sudo tapkvm-server admin kvm firmware                       # the firmware of a Pico (D248); --update installs the one of this release, --github the newest one (D275)
sudo tapkvm-server admin config set console.enabled=1 console.port=/dev/ttyUSB0 console.baud=115200   # serial console of the source (D76); open it in the admin page
sudo tapkvm-server admin firewall status                    # on/off, which ports are open and why
sudo tapkvm-server admin firewall on                        # also: off; asks you to press Enter to keep it (without a terminal: --yes)
sudo tapkvm-server admin firewall allow 8080/tcp --from 192.168.1.0/24 --note "my service"   # deny 8080/tcp closes it
sudo tapkvm-server admin radio status                       # Wi-Fi and Bluetooth: on or off (D220)
sudo tapkvm-server admin radio wifi hotspot                 # Wi-Fi only for the setup hotspot; or: on, off
sudo tapkvm-server admin radio bluetooth off                # or: on
sudo tapkvm-server admin tunnel status                      # remote access: on/off, hostname, state of cloudflared (D159)
sudo tapkvm-server admin tunnel off                         # turn remote access off; turn it on in the admin page
sudo tapkvm-server remote-access                            # prints on or off from the saved settings, also while the server is stopped
sudo tapkvm-server admin tunnel page-off                    # close and lock only the admin page over the internet (D188); page-on opens it again
sudo tapkvm-server admin login-code alice                   # one-time sign-in link for the admin page, 10 minutes (D188)
sudo tapkvm-server admin terminal allow --user alice         # let the admin page open a web terminal as this account (D113); also: status, deny
sudo tapkvm-server admin tools status                       # fail2ban, needrestart, apt-listbugs, libpam-tmpdir (D119); also: enable
sudo tapkvm-server admin power status                       # is the source on; which actions are set up (D75)
sudo tapkvm-server admin power wake                         # also: press, force-off, reset
sudo tapkvm-server admin power confirm-pins                 # the power pins are right for this board, after the card moved (D193)
sudo tapkvm-server admin config set power.wol_mac=00:1a:2b:3c:4d:5e power.button_line=17
sudo tapkvm-server admin kvm media                          # virtual media: what is in the drive, images, free space (D74)
sudo tapkvm-server admin kvm media-insert rescue.iso        # --disk for ISOs over 2.3 GB, --writable to let the source write
sudo tapkvm-server admin kvm media-eject
sudo tapkvm-server admin kvm macros                         # saved macros; add a name to print one (D73)
sudo tapkvm-server admin kvm macro-set "Open menu" menu.txt # add/replace from a file (- = standard input)
sudo tapkvm-server admin audit verify | audit list --limit 50
sudo tapkvm-server admin logs --level warn --limit 100 --grep hdmi
sudo tapkvm-server admin flush                              # write the RAM database to disk now (verified)
```
The group names and what each allows are on the admin page under Clients & users → Permission groups. The built-in groups are Viewer, Operator, Auditor, Administrator, Security officer, User manager, System administrator and App operator.

**Settings, OpenWrt-`uci` style (D64).** Every runtime setting the admin page has, with the same rules:
```bash
sudo tapkvm-server admin config show                    # key='value' for everything (# default, # read-only, # staged)
sudo tapkvm-server admin config show kvm -v             # one section, with type, range, default and description
sudo tapkvm-server admin config get session.idle_minutes
sudo tapkvm-server admin config set kvm.mouse_mode=absolute quality.auto=0   # checked now, staged
sudo tapkvm-server admin config delete kvm.rel_step     # stage: back to the default
sudo tapkvm-server admin config changes                 # what's staged
sudo tapkvm-server admin config revert [key]            # drop staged changes
sudo tapkvm-server admin config commit                  # apply all at once (all or nothing), audited
sudo tapkvm-server admin config set audio.enabled=0 --now   # set and commit in one go
sudo tapkvm-server admin config export > tapkvm.conf       # non-default settings as key=value (no secrets)
sudo tapkvm-server admin config import tapkvm.conf         # stage them on this or another device
```
- `set` checks each value. `commit` checks the rules across settings (e.g. idle time ≤ session length). Nothing is written unless everything passes.
- With these commands, only **root** can commit a change (D188).
- A running server applies changes at once (pipeline, EDID, remote control, session times, cipher, system log, NTP). A stopped server applies them on its next start.
- Every change is one audit entry (`settings.change`, old → new, secrets never shown). Staged changes live in RAM (`/run/tapkvm-server`) until committed.
- The older `admin settings` / `settings set` still work (same rules).

- Use `sudo` for each command. Only root can run a command that changes something. The service account of the server can run those that only read (D188).
- Add `--json` to any command for script-friendly output.
- With the server **stopped**, the same commands edit the database file directly and flush it with verification. But `pair`, `login-code`, `tunnel`, `kvm status`, `kvm test`, the `kvm media` commands, `power`, `firewall` and `tools` need the running server.
- While the server is **running**, the commands always go through the server. The commands refuse to edit the file under a running server, because the server's RAM copy would overwrite those edits.

**Other helpers:**
```bash
sudo tapkvm-server pipeline         # the GStreamer command that runs now, or the command for each level while the server is stopped
tapkvm-server edid --profile 1080p30   # the EDID written to the C790
tapkvm-server fingerprint           # TLS certificate fingerprint
tapkvm-server board                 # the board profile in use; `board list` shows all
sudo tapkvm-server board set auto   # detect the board again; or a profile, for example raspberrypi/pi-3
```

**The configuration file.** `/etc/tapkvm/config.toml` has the values that the server needs before its database opens. Only root can change it. A key that is not in the file has its default. Restart the server after a change: `sudo systemctl restart tapkvm-server`. A value from the admin page or from `admin config` comes before the value of this file.

| Section | Keys (default) |
|---|---|
| `[server]` | `name` (the hostname), `bind` (`0.0.0.0`), `https_port` (443), `http_port` (80, 0 turns it off), `data_dir` (`/var/lib/tapkvm`), `max_viewers` (6), `device_token_days` (90), `web_session_hours` (12) |
| `[video]` | `backend`, `device` and `encoder` (`auto`), `edid_profile`, `width`, `height` and `fps` (1920, 1080, 30, for a source that does not tell its mode), `keyframe_interval_s` (1), `zero_copy` (true), `gst_launch` (`gst-launch-1.0`) |
| `[audio]` | `enabled` (true), `alsa_device` (`auto`), `bitrate` (96000) |
| `[quality]` | `auto` (true), `pinned_level` (0), `budget_kbps` (16000) |
| `[network]` | `manage_wifi` (true), `netd_socket`, `wifi_iface` (`wlan0`), `hotspot_ssid_prefix` (`TapKVM-Setup`), `offline_timeout_s` (120), `hotspot_retry_s` (300), `hotspot_password_file` |
| `[logging]` | `filter` (`info`), `retention_days` (90), `max_rows` (100000), `audit_retention_days` (365) |
| `[kvm]` | `keyboard_dev` (`/dev/hidg0`), `mouse_dev` (`/dev/hidg1`), `media_dir` (empty: `media` in the data folder) |
| `[terminal]` | `allowed` (false), `users` (empty). Use `admin terminal` to change them (D113) |
| `[board]` | `id` (`auto`). Use `board set` to change it (D154) |

## How TapKVM keeps the stream alive (what you will see in the log)

| Situation | What happens | Log |
|---|---|---|
| Short frame gap (>0.7 s) | Viewers keep the last frame with "Buffering…". Audio pauses | `warn input unstable` |
| No frames for 3 s / pipeline died | **Recovery ladder:** restart pipeline (×2) → HDMI rescan (EDID re-write = re-plug) → disable zero-copy → reload capture drivers → repeat with backoff ≤ 30 s | `warn video input failure #n …`, `error … keeps failing after 5 attempts` |
| Cable unplugged / source off | "No HDMI signal" on viewers. TapKVM checks every 1 s. It rescans after 30 s, then less often (at most 10 min apart). It reloads the drivers once, after 5 min | `warn HDMI input lost`, `error … still unavailable after 60 s` |
| Source resolution changes | Pipeline restarts with new settings. Viewers reset their decoder | `info HDMI source mode changed` |
| 1080p30 cannot be sustained on 2-lane CSI | Switches EDID to 1080p25 and remembers it (D3) | `warn … switching EDID to 1080p25` |
| A capture card on *Automatic* fails two times in its better mode | The card goes back to its usual mode. TapKVM tries the better mode again when a setting for it changes, or after you disconnect the card for 10 seconds | `warn The capture card gave no stable picture at …` |
| The light encoder of the second stream fails | The main stream starts again without it. The next try is after 10 minutes, then later | `warn the light stream failed: …` |
| The video process with two streams ends | Both start again one time. If it ends again, the main stream runs alone | `warn the video with both streams ended: …` |
| Many viewers / weak Wi-Fi | Bitrate, then 720p, then 720p30. Quality steps back up when viewers leave or Wi-Fi recovers | `info quality level a -> b (reason …)` |
| Audio wires disconnected | "No audio" on viewers. TapKVM probes again after 5 s, then less often, at least once a minute | `info audio unavailable …` / `info audio started` |
| Wi-Fi drop | Reconnect after 30 s, radio restart after 60 s, setup hotspot after 2 min | `netd: Wi-Fi disconnected …` |
| Wi-Fi chip hung (says connected, nothing gets through) (D61) | TapKVM pings the router every 30 s (only after the router answered in this boot). After 90 s without an answer, or when the chip stops answering, TapKVM reloads the Wi-Fi driver. If it is still broken after 5 min, the device reboots (at most 3 times a day). It does not reboot when another network works, for example a cable. A box that never had Wi-Fi is not repaired (D242). The audit trail shows all of it as actor `system` | `netd: Wi-Fi chip not answering …`, audit `wifi.driver_reload`, `system.auto_reboot` |
| Signal locked but no picture | After 2 "no frames" failures the dashboard and viewers show **"probably HDCP-protected"** (G6). Unsupported modes (e.g. 1080p60, 4K) and "no signal" get their own text | `warn input diagnosis: …` |
| Server hangs (deadlock, stuck I/O) | systemd watchdog (G1): no health ping for 60 s → service restarted | `journalctl -u tapkvm-server` shows `Watchdog timeout` |
| Under-voltage / throttling | Logged and alerted (G8) | `warn power problem: under-voltage now …` |
| Clock not synchronised | Dashboard banner. TapKVM corrects the clock from LAN/DHCP NTP, HTTPS time, the last known time or an admin's browser (D40) | `warn clock: …`, `warn system clock corrected by …` |

## Storage and the system disk

- The database (users, devices, settings, logs, audit) lives **in RAM**.
- TapKVM writes it to `/var/lib/tapkvm/tapkvm.db`:
  - within 10 s of any security change (adjustable 10–120 s, Settings → Device → Storage, D52)
  - every 10 minutes (adjustable 5–60 min)
  - at shutdown
  - on `admin flush` / **Save to disk now** (Dashboard → Storage & integrity).
- Each write is **hash-verified**, and the previous file is kept as `tapkvm.db.prev`.
- A power cut loses at most ~10 s of account changes or ~10 min of log lines.
- **After an update (D260):** the file has the number of its format. TapKVM changes an older database in RAM, all steps or none, and the audit trail says `db.migrated`. The database from before stays for 30 days as `tapkvm.db.before-update`. If a step fails, the file does not change, and the updater goes back to the version before.
- **Corrupted file?** On start, TapKVM loads `tapkvm.db.prev`, and keeps the damaged file as `tapkvm.db.corrupt-<time>`. The bell, the alert channels and the audit trail (`db.recovered`) say so. If both saves are damaged, TapKVM starts empty (`db.lost`).
- **Checked while it runs:** the job *Check system health* (each hour) reads both saves from the disk and compares them with their SHA-256 checksums. If one changed, TapKVM writes it again from RAM, and the bell and the audit trail say so (`db.repaired`). System → Health shows the result, and also checks the certificate file.
- **What a checksum does not prove:** it finds damage, not a person with root access who changes the file and its checksum. The audit trail is a chain of hashes (*Verify*), and backups are encrypted and authenticated.
- **The disk itself (D223):** System → Health shows errors of the file systems (ext4, btrfs, XFS, F2FS, FAT) and of the disk, checked each hour. The job *Read test of the system disk* reads the whole disk once a month (System → Jobs: *Off*, *Weekly* or *Monthly*, and *Run now*). It finds places that cannot be read, on each distribution. It does not find a file that has wrong data and can still be read.
- **Repair a file system:** this is not possible while the system uses it. Turn the device off, put the card in another Linux computer, and run `sudo fsck -f` on the partition. If errors come back, replace the card.
- **Both saves are on the same card.** They help after a power cut or a damaged file, but not if the card fails. For this, use a scheduled backup to a USB drive or a network share (§ Backups below).
- **Damaged certificate:** TapKVM starts with the self-signed certificate from before, or with a new one (`tls.replaced`). Each app asks once to accept it. The damaged files stay as `cert.pem.damaged` and `key.pem.damaged`.
- **Empty or zeroed `config.toml`:** TapKVM uses the defaults, and the bell shows an error. A mistake in the file still stops the server.
- **Damaged device key (`secrets.key`):** the server does not start, because it cannot read the authenticator secrets. Install again and restore a backup.
- **Retention:** the log keeps 90 days (max 100,000 events) and the audit trail keeps 1 year (`[logging]` in the config).
- **SSD or NVMe instead of an SD card (D134):** the installer does not change the journal, `/tmp` and swap of the system. Only the write schedule of the database above applies.
- **Before a reboot (D142):** *Reboot device* and *Restart service* on the admin page first write the request to the audit trail. Then they save the database and event log to disk. If that save fails, they say why and ask you to accept the loss (asked every time). If systemd stops the server for any reason, the server records `server.stop` and saves again. Its log then says `saved to the system disk before stopping`.
- **System journal:** in RAM by default (`journalctl -u tapkvm-server`). The log of TapKVM itself is not kept in RAM only. Before any reboot or shutdown (the admin page, a job, the Wi-Fi self-repair, or `reboot` over SSH), the root helper does two things (D142). It copies the journal of this boot to `/var/lib/tapkvm/system-log/before-<reboot|shutdown>-<time>.log` (the newest three are kept). Then it syncs the disks. Settings → Device → Storage can keep the journal on the system disk instead (written every 5–60 min, capped at 16–256 MB). This is useful as SOC 2 evidence of system events across reboots. The setting is the file `/etc/systemd/journald.conf.d/tapkvm-zz-storage.conf`, and the installer keeps it when you run it again.

## Time

Many boards have no battery-backed clock. TapKVM corrects the clock automatically (D40). It never overrides a clock that NTP synchronised:
1. **NTP** through the client that runs:
   - systemd-timesyncd (drop-in `/etc/systemd/timesyncd.conf.d/50-tapkvm.conf`)
   - chrony (`/etc/chrony/sources.d/tapkvm.sources`, reloaded with `chronyc reload sources`).

   With ntpd, ntpsec or no NTP client, Settings → Device → Time says so. HTTPS time still corrects the clock.
   Each server is in the list once, whatever its letter case. This includes a router that also announces itself over DHCP.

   An older version can have saved a list with repeats. TapKVM cleans that list once and writes the clean-up to the audit trail.
   The order of preference is:
   - your own servers (Settings → Device → Time → *Extra NTP servers*)
   - the public pool
   - the NTP servers that your router announces (DHCP)
   - the router itself.

   If no internet server answers within 20 s, TapKVM tries **only the local network** for 15 s.
   After a local-only sync, TapKVM checks every 10 minutes if the internet is reachable.
   For this check it makes a TCP connection to an HTTPS time source and sends no data.
   If the internet is reachable, TapKVM syncs from the internet again.
2. **HTTPS time** when NTP is unreachable: the `Date` header of several sites (default Cloudflare, Google, Apple), each listed once. Applied when at least two agree within 3 s.
3. **Never backwards:** after a power cut the clock is moved forward to the last trusted time saved in the database.
4. **Your browser:** when you sign in to the web GUI, the browser sends its time.
   While the clock of the Pi is untrusted, TapKVM uses that time to check your authenticator code.
   TapKVM also sets the clock from that time.
   You can also press **Set clock from this browser** (Settings → Device → Time).

**Forced NTP sync at boot and every hour:** TapKVM refreshes the NTP server list and restarts timesyncd, so that it queries at once. Then TapKVM waits up to 20 s for the kernel to report the clock synchronised. The log says `NTP sync (boot): synchronised`, or it shows a warning and TapKVM tries HTTPS time at once. Between those, timesyncd keeps polling on its own.

Settings → Device → Time shows the server time, the difference to your browser, and the last correction. **Sync now** does the same forced NTP sync. If NTP is not synchronised, it also tries HTTPS time once.

Log lines: `warn system clock corrected by +N s (source: …)`. Audit action: `clock.set`.

## A new address, another board, a new hostname

- **A new IP address (D192):** you do nothing. The apps find the box by its certificate and save the new address. The audit action is `system.address_changed`.
- **The card in another board (D193):** this works for boards that start from the same system, such as two Raspberry Pi models. The bell shows what to check. The power buttons stay off until you confirm their pins (Settings → Remote control → Power). If you accepted video above the limit of the old board, TapKVM asks again on the new one. The audit actions are `hardware.board_changed` and `power.pins_confirmed`.
- **A copy of the card in a second device:** never run both at the same time. The apps cannot tell them apart, because both have the same certificate and sign-ins. The bell shows a warning when the data of a device starts in another device, also after a restore. Nothing is locked. For a second device, run `setup-pi.sh --reset` on one of them. TapKVM compares the serial number of the board, or of the firmware of a PC. It stores only a digest of the number. On a PC, only root can read the number, so the root helper gives the digest. The check needs a helper of version 1.5.0 or later. Some devices have no such number. There, only another model gives the warning.
- **A new hostname:** use `sudo hostnamectl set-hostname NAME`. TapKVM uses the name after about 10 seconds. The audit action is `system.hostname_changed`. The certificate stays the same.
- **Another board family:** install TapKVM there and restore a backup.

## Alerts, log forwarding, metrics

- **Alerts (Settings → Integrations → Alerts & log forwarding):** webhook (JSON), ntfy topic, and/or e-mail through SMTP. TapKVM sends errors, and warnings about the Wi-Fi fallback, power and the clock. "All warnings" and "New network address" are optional. Alerts are batched for 10 s. Each message is sent at most once per 30 min, with at most 20 batches per hour. While offline, TapKVM tries again every minute. **Send test alert** shows per-channel results.
- **Remote syslog:** `host[:port]` (UDP, RFC 5424, facility local0). Everything in the operational log, including audit lines, at the chosen level.
- **Prometheus:** System → Maintenance → *Monitoring & client updates* → **New metrics token**, then scrape `https://<pi>/metrics` with `Authorization: Bearer <token>` (skip TLS verification or pin the certificate). Metrics: `tapkvm_up`, `tapkvm_input_state{state}`, `tapkvm_input_fps`, `tapkvm_light_stream`, `tapkvm_light_fps`, `tapkvm_viewers`, `tapkvm_quality_level`, `tapkvm_power_problem`, `tapkvm_temperature_celsius`, `tapkvm_db_flush_error`, `tapkvm_clock_ok`, `tapkvm_recording`, …

## Home Assistant

Settings → Integrations → **Home Assistant** (D43). Both parts are off until you turn them on.

**Camera:**
1. Tick **Offer the camera stream** and save (port 8554 unless changed).
2. **Add Home Assistant login** → copy the user name and password (shown once).
3. In Home Assistant: Settings → Devices & services → **Add integration** → **Generic Camera**.
   - Stream source: `rtsp://<pi-name-or-ip>:8554/stream`, still image URL empty.
   - RTSP transport **TCP**, authentication **digest**, the user name and password from step 2.
4. The camera shows in dashboards and in the Home Assistant phone app.

**On a phone without Home Assistant** (home network or VPN):
1. Install **VLC** (App Store / Google Play, free). Other RTSP players work too, e.g. tinyCam Monitor (Android) or any app with "RTSP / IP camera" support.
2. In TapKVM: **Add Home Assistant login** named after the phone (e.g. "Ali's phone").
3. Scan the **QR code** shown with the phone camera and copy the address, or type `rtsp://<user>:<password>@<pi>:8554/stream`.
4. VLC: *Network* / *Open network stream* → paste → play. It works with VLC's default settings (UDP). On weak Wi-Fi, switch VLC to TCP for fewer glitches: Android *Settings → Advanced → RTP over RTSP (TCP)*, iOS *Settings → Network → RTP over RTSP (TCP)*.
5. To remove a phone's access, revoke its login.
- Revoke a login in the same card: it stops working at once and its stream ends. The dashboard's viewer list shows Home Assistant as a viewer while it watches.

**Status card (MQTT):**
1. In Home Assistant, install the **Mosquitto broker** add-on and the **MQTT** integration.
   Then create a Home Assistant user for TapKVM (Settings → People → Users), e.g. `tapkvm`.
2. In TapKVM: broker `homeassistant.local` (or its IP), port 1883, that user and password, tick **Send status to Home Assistant**, save. The card shows **MQTT connected**.
3. A device **"TapKVM <name>"** appears in Home Assistant.
   It shows HDMI input, HDMI signal, resolution, watching now, audio, source power and recording.
   Its diagnostics show temperature, power problem and Wi-Fi signal.
4. Optional: **Allow control from Home Assistant** adds a *Recording* switch and three buttons: *Rescan HDMI input*, *Wake source* and *Source power button*. Every use is in the audit trail as `homeassistant`.
5. If you turn the status card off, TapKVM deletes its retained messages from the broker. The device then goes from Home Assistant. A change of the broker or the prefix does the same. This works only while TapKVM is connected to that broker. If it is not, delete the device in Home Assistant.
- Example automation: *When "HDMI signal" turns off for 1 minute → notify my phone.*

## Recordings

- Dashboard → **Start recording**, or System → Storage & backup → *Recordings* (where, sub-folder, optional time limit).
- Files are Matroska (`.mkv`, H.264 + Opus, copied without re-encoding, plays in VLC, mpv, ffmpeg). Where the source has no sound, the sound track has silence (D230). A new file starts on every pipeline restart (resolution or quality change) and every 30 min. If nobody watches at the start, the first file waits up to 10 s for the best level.
- **Not on a disk that wears without asking:** the system disk can be an SD card, eMMC or of unknown kind. Then a folder on it asks the admin to accept the wear risk first. TapKVM remembers the answer per folder until you reset it under Settings → Security → *Accepted risks* (D142). Use another drive, a network share or the RAM folder if you can. For a USB stick under `/media` or `/mnt`, mount it so that user `tapkvm` can write (e.g. `uid=tapkvm` for FAT/exFAT). The RAM folder is `/run/tapkvm-server/recordings` (max 100 MB unless a larger cap is accepted, lost at reboot). Recording stops when less than 200 MB are free (20 MB for the RAM folder).
- Snapshots: **Snapshot (PNG)** in Live preview, **P** in the desktop client, or *More*, *Save snapshot* in the apps for phones and tablets.

## Backups and moving to a new SD card

Backups are **encrypted** files (`.tapkvmbak`, AES-256-GCM, D107). They contain users, devices, settings, the audit trail, the TLS certificate, config, Wi-Fi profiles and the SSH policy.

1. **Set a recovery passphrase first:** System → Storage & backup → *Backups* → *Set passphrase*. This device opens its own backups by itself. A new SD card or another device needs the passphrase. Keep it in a password manager, because TapKVM cannot show it again.
2. **Make backups:**
   - *Back up now* makes one in the background. The backup appears in the list when it is done and stays until you delete it.
   - The **schedule** (daily or weekly, keep the newest N) writes into the same folder. TapKVM deletes scheduled backups older than 90 days, but always keeps the newest. Each run leaves one audit entry (`backup.created`) with the new backup and the names of the deleted ones. If TapKVM cannot delete an old backup, the entry, the job and the log say so. Then examine the write permission of the folder. A failed run leaves one entry for each reason, until a scheduled backup works again.
   - All backups go to the folder chosen under *Schedule* (a USB drive or network share is best). Until you choose one, they go to the own storage of this device.
   - The dashboard reminds you when there was no backup in the last 30 days.
3. **Take one off the box:** *Download* in the list (elevated). The file stays encrypted.
4. **On the new card:** run the installer and sign in with the new admin.
   Then open System → Storage & backup → *Backups* → *Restore from a file* and give the recovery passphrase.
   The certificate comes back, so viewers keep their pinned fingerprints.

**How a restore works (D108).** Nothing changes until you confirm:

1. *Check:* TapKVM decrypts and unpacks the backup into a folder that only root can enter (`/var/lib/tapkvm-restore`). It refuses a backup with two entries for one file.
   It checks every file and the database.
   The page shows what the backup holds: when and where it was made, its Linux accounts and its Wi-Fi profiles.
   It also shows the hardware settings that this device keeps.
   The HTTPS port comes from the backup. If it is a different one, the page shows the port to use after the restore.
   If the certificate or the configuration in the backup is damaged, this device keeps its own. The page says so.

   A backup from an older TapKVM is fine (settings of features added since keep the values of this device, D92).
   TapKVM refuses a backup from a *newer* TapKVM: update first.
   The check needs free space of about four times the backup.
2. *Choose whose accounts:*
   - **keep this device's** (the default): the web accounts, second factors, Linux accounts and hostname of this device stay.
     Thus nobody that you removed after the backup comes back.
   - **Use the backup's** (the default on a fresh install): the web accounts and hostname of the backup come back.
     TapKVM creates its Linux accounts again with their SSH keys and sudo rights.
     It never sets a password: set one on the Linux users page.
3. *Apply:* the service stops and TapKVM copies aside the files that it replaces.
   Then it installs the files of the backup one by one, and the service starts.
   If the service does not answer within 90 s, TapKVM puts everything back and the audit trail says why.

With either choice, TapKVM signs everyone out and every paired app must pair again. Wi-Fi networks from the backup work on any Wi-Fi interface (the hotspot uses the interface of this device).

The hardware settings of this device always stay: the board, the capture, audio and USB devices, and the Wi-Fi interface. The data folder and the choices of the installer stay too. This device also keeps its own backup key, so its earlier backups still open. TapKVM adds the key of the backup, and then the other backups from that device open here too. If you do not apply a prepared restore within an hour, TapKVM deletes it.

What the restore did with the accounts:

- The metrics token of a backup never comes back: it is off, or it is the one of this device.
- The audit trail has the result (`backup.restore_applied`), and the names of accounts and Home Assistant logins that came back or went (`backup.accounts_changed`).
- If this device's accounts cannot be kept, the result says `failed` and the bell shows it. The old database then stays in the data folder as `tapkvm.db.before-restore.failed-<time>`.

TapKVM no longer restores older plain `.tar.gz` backups (D133), only `.tapkvmbak`. Delete any that you still have, because they are not encrypted.

## Reset a device

`sudo ./scripts/setup-pi.sh --reset` (or from the PC: `scripts/device/deploy.sh USER@DEVICE -- --reset`) removes every TapKVM account, setting and paired app. It also removes the audit trail, the TLS certificate and the hotspot password, then installs TapKVM as new. It asks you to type `RESET`. The operating system, its packages, Linux accounts and saved Wi-Fi networks are kept. Take a backup first if you want any of the data (D82).

If remote access is on, the reset stops the tunnel and deletes its token (D159). Delete the tunnel in Cloudflare too if you no longer need it.

The reset itself goes into the audit trail before the data goes. A copy of the trail stays in `/root/factory-reset-<time>.audit.jsonl`, and the audit collector gets the entry (D140). The script shows a warning if there is no new copy, or if the collector did not get the entry. The reset continues.

## Updates

Updates come as one signed file per CPU type, `tapkvm-<version>-<target>.tapkvmpkg`: the server and the installer with its scripts, service files and board/OS profiles (D89). Make one with `cargo xtask bundle --version X.Y.Z --target TRIPLE --binary PATH -o FILE` (`scripts/release.sh` does it for every target, see docs/BUILD.md).

- **Admin page:** System → Maintenance → **Update TapKVM**: upload the package, follow the installer log, or *Go back to the previous version*. *Go back* does not go further than 1.2.0 (D172). Root can go further with `sudo tapkvm-server admin update rollback`.
- **From GitHub releases (D133):** on the same card, set the repository (`owner/name`). The job *Look for updates on GitHub* (daily, System → Jobs) asks for the newest release of the server (D179). *Download and install* gets the package built for the exact target of this device. It installs the package with every check below. *install by itself at night* (on by default, D199) lets the box install it, see below. *Reinstall this version* (D163) shows when the newest release is the one that runs. It downloads that release again and installs it with the same checks and rollback. Use it for an install with damaged or changed files. A GitHub release must carry the `.tapkvmpkg` files under their usual names (`tapkvm-<version>-<target>.tapkvmpkg`) and have the tag `server-v<version>`. A joint release of server and clients has the tag `v<version>`.
- **Firmware of a Pico (D275):** the card *Pico firmware* on the same page installs the firmware of the newest release, from the same repository. It never starts by itself. See [the firmware guide](../firmware/README.md#update-from-tapkvm).
- **Automatic installation (D199):** on by default. A value that nobody saved is on, and a stored 0 is off.
  - The box installs between 03:00 and 05:00 local time, with a trusted clock.
  - It installs only while nobody controls, records or watches, and while no terminal is open. The camera stream of Home Assistant and full-screen displays do not count.
  - It waits while a job, a backup, a restore or another update runs.
  - If the box is in use each night, the version waits. After two days, a warning goes to the log and the alerts.
  - *Run now* on the job obeys the same rules. *Download and install* installs at once.
  - An install from a `.deb` or `.rpm` never updates itself. The job only says that a version is there.
  - Turn it off on the card, or with `sudo tapkvm-server admin config set update.github_auto 0`. If the job is off, nothing installs by itself.
- **Installed from a `.deb` or `.rpm` (D224):** use the Update card, the updates at night, or apt or dnf with a downloaded package. After an update from the page, TapKVM downloads the signed package of the same version and installs it with apt or dnf. Thus the package manager always knows the version that runs. The Update card shows this in the line *Package record*.
  - If GitHub cannot be reached, the update is still complete. The daily job *Look for updates on GitHub* tries again. To start it now, click **Run now** in System → Jobs.
  - Without an internet connection, copy `SHA256SUMS`, `SHA256SUMS.sig` and the package of the release to a folder. Then run `sudo tapkvm-server admin update sync-package --from <folder>`.
  - `apt-mark hold tapkvm-server` keeps the installed version. TapKVM then does not update by itself at night.
- **Safety (D134):**
  - A package must match the CPU exactly (D194: there is no package for ARMv6).
  - Only one update job runs at a time.
  - If the install of a GitHub release failed, stopped or rolled back, the job does not install that release by itself again. *Download and install* can still install it.
  - Pre-releases (`1.1.0-rc.1`) sort before their release.
- **Installs that bypass the page** (the installer over SSH, a `.deb` or `.rpm`) are recorded at the next start (audit `version.installed`). The Update card lists every version change with how it was installed.
- **Command line (root):**
  ```bash
  sudo tapkvm-server admin update apply tapkvm-1.4.0-armv7-unknown-linux-musleabihf.tapkvmpkg
  sudo tapkvm-server admin update status      # installed/previous release, last update, log
  sudo tapkvm-server admin update rollback    # back to the previous release (asks first)
  sudo tapkvm-server admin update keys        # signing keys this device trusts
  ```
- **What happens:**
  1. TapKVM checks the package:
     - the signature against `/etc/tapkvm/update-keys/`
     - the SHA-256 of every file
     - no path that leaves its folder
     - the CPU type
     - not older than the running version (`--allow-downgrade` on the command line overrides that).
  2. TapKVM unpacks it into `/opt/tapkvm/releases/<version>-…/`. It keeps a copy of the database with the release that it leaves.
  3. A separate systemd job (`tapkvm-update-<time>`) runs the new release's installer, then waits up to 2 minutes for TapKVM to answer.
  4. If TapKVM does not answer, the database copy is put back and the previous release is installed again. Audit entries made in between are added again at start, so none are lost.
     - If the database copy is damaged or cannot be put back, the previous release runs with the database of now. The result is then *failed*, and the log tells why.
     - If the job stops before its end (a power cut, for example), the result is *stopped before its end*. The page names the installed version. Install the update again, or go back.
  5. TapKVM keeps the current and previous release and removes older ones. Logs: `/var/log/tapkvm-update/`.
- **Shell, without a package:** `sudo ./scripts/setup-pi.sh --binary ./tapkvm-server --skip-packages` (keeps data). The next package update then records what is installed as the release to go back to.

**Go back to the previous version.** TapKVM first checks the program and the database copy of the previous release. If one of them is damaged, nothing changes. Then TapKVM keeps a copy of the database of now with the version that it leaves. So each version gets the database as it was when TapKVM left it, also when you go back more than one time. If the previous version does not answer, the version of now comes back with its database.

- A step back gives an entry in the audit trail (`update.rolled_back`) and an alert. An update that failed or stopped gives `update.finished` and an alert.
- The version that you left does not install itself again at night. *Download and install* can still install it.
- If the database copy of the previous release is damaged, root can go back with the database of now. Remove `db-before-update.db` and `db-before-update.db.sha256` from the folder of that release in `/opt/tapkvm/releases/`. Then go back again.

## System updates (D197)

TapKVM can install all updates of the operating system: apt, dnf or pacman. The root helper starts the run as its own systemd unit, `tapkvm-system-updates`. A restart of TapKVM does not stop it.

**The job:** *All other system updates* in System → Jobs is off by default. The settings are in `tapkvm-server admin config` too:

| Setting | Values | Default |
|---|---|---|
| `job.system_updates.every` | `off`, `monthly` | `off` |
| `sysupdates.day` | `first-sunday` to `last-saturday`, or `1` to `31` | `first-sunday` |
| `sysupdates.from`, `sysupdates.to` | local time `HH:MM` | `03:00`, `05:00` |
| `sysupdates.restart` | `ask`, `needed`, `never` | `ask` |

The same from a shell. The running server does the work, and each change is in the audit trail:
```bash
sudo tapkvm-server admin updates status                          # schedule, last run with its packages, waiting restart
sudo tapkvm-server admin updates schedule monthly --day last-friday --from 01:00 --to 04:00 --restart needed
sudo tapkvm-server admin updates schedule off
sudo tapkvm-server admin updates run                             # now, also outside the window
sudo tapkvm-server admin updates log                             # the last run; add its number for an older one
sudo tapkvm-server admin updates restart                         # refused while someone uses the device, unless --force
sudo tapkvm-server admin updates postpone                        # one hour; --window: to the next window
```
`admin update` (without the s) is for updates of TapKVM.

A window that ends before it starts goes over midnight. In a month without the day, the last day applies. A window that was missed while the device was off is not made up for. If no run was possible in a window, TapKVM sends an alert with the last reason.

**The steps are fixed:** repair an interrupted installation, read the package lists, install all updates, remove packages that nothing needs, delete the downloads. The run answers no questions and keeps the config files that you changed.

**A run does not start** in these conditions:
- Another program uses the package manager.
- An update of TapKVM, a backup, a restore, a fix or a Lynis scan runs.
- Less than 500 MB are free for the system or the package cache, or less than 64 MB in `/boot` or `/boot/firmware`.
- TapKVM records, the clock is not trusted, or the power supply gives too little voltage now.
- On Fedora and Enterprise Linux, `/etc/dnf/vars/releasever` names another release of the distribution.

On Debian, Ubuntu and Raspberry Pi OS, the run reads the package lists again and then stops if they lead to another release. An example is a source with the name `stable` after a new release of Debian. Change the sources, and start the run again.

**What stays as it is:**
- The packages of TapKVM. The run leaves them out, and apt or dnf can still update them by hand.
- Packages that you hold (`apt-mark hold`), exclude (`excludepkgs`) or ignore (`IgnorePkg`).
- Packages that TapKVM needs. If the updates remove one of them, the run stops before the installation. If only the clean-up removes one, the run leaves out the clean-up.

**Time limits:** 15 minutes for the lock of the package manager, 30 minutes for the lists, 3 hours for the installation. After the lock time, the run ends as `busy`. After each other limit, TapKVM reports that the step still runs. It does not stop the package manager.

**Records:** `/var/lib/tapkvm-updates/records/` has the state (`state.json`) and the logs of the last 12 runs. Only root can read them. If a run was cut off, start the next one: it repairs the packages. By hand:
```bash
systemctl status tapkvm-system-updates                          # does a run work now?
sudo ls -t /var/lib/tapkvm-updates/records/                     # the logs, newest first
sudo dpkg --configure -a                                        # repair on Debian, Ubuntu and Raspberry Pi OS
sudo apt-get update; sudo apt-get -f install                    # also if the first command failed
sudo dnf upgrade --refresh --exclude='tapkvm*'                  # repair on Fedora and Enterprise Linux
sudo dnf remove --duplicates --noautoremove --exclude='tapkvm*' # after the upgrade. Read the list before you say yes
```
On Arch, an interrupted pacman leaves `/var/lib/pacman/db.lck`. TapKVM never deletes this file. Delete it if no pacman runs.

**The restart after a run** (`sysupdates.restart`): `ask` waits for a person, with an item in the bell. `needed` restarts by itself, only in the window. `never` does nothing.

An automatic restart waits while someone controls, records or watches, and while other work runs. Home Assistant and full-screen displays do not hold it back. All apps show a countdown of 5 minutes. Who may take control or manage the system can postpone it by an hour, three times in a window. After three windows without the restart, TapKVM sends an alert.

There is one automatic restart for each run. If a restart is still needed after it, TapKVM asks. After the start, TapKVM checks the admin page, the root helper, the network and remote access for up to 5 minutes. A fault is an alert.

Systems that are updated as one image (rpm-ostree) and systems with only yum do not have this function.

**Kernels:** TapKVM asks for a restart only for a newer kernel of the type that runs, for example `-rpi-v8`. Raspberry Pi OS installs the kernels of all board types together.

## Scheduled restarts

The jobs *Restart the device every day* and *every week* are in System → Jobs (D133). Both are off by default. They restart the whole device between 03:00 and 05:00 local time. They never restart a device that started less than an hour ago, and never with an untrusted clock. The first restart comes a full day or week after you turn the job on. Each restart is in the audit trail (`system.reboot`).

A scheduled restart waits while another job, an update, a backup, a Lynis scan, a fix or the system updates run (D172, D197).

Like *Reboot device*, a restart job first notes the run and saves the database and event log to the system disk. If the save fails, a scheduled restart does not restart (the run shows as failed with the reason). *Run now* asks you to accept the risk of a restart without a save.

Clock jumps do not double or skip scheduled work. After the server runs a job (or makes a scheduled backup) itself, the next run waits for a full period of real time. The server measures this time on a separate clock. Changes to the wall clock do not move that clock. Thus a clock set an hour or a day forward or back does not run the job again early or hold it back. This is also true for a clock set a year ahead and then corrected.

A scheduled backup that fails does not start a new period. TapKVM tries it again after 10 minutes, then about every 70 minutes.

Nothing runs on a schedule while the clock is untrusted, scheduled backups included.

## Client updates

Publish builds on the Pi under `/var/lib/tapkvm/clients/<platform>/tapkvm-client[.exe]` (the Files tab, or `scp`). Put a `VERSION` file with the version of the client beside it (for example `1.4.0`). A build without this file is not offered. The platforms are:

- `linux-x86_64`, `linux-aarch64`
- `linux-armv6` (only for clients of 1.0.14 and older. No release has this build)
- `linux-armv7` (32-bit ARMv7: Pi 2/3/4 on a 32-bit OS, many SBCs)
- `linux-x86_64-compat`, `linux-aarch64-compat`, `linux-armv7-compat` (the client for older Linux systems, D153)
- `linux-riscv64` (an existing `linux-arm` folder is read as the ARMv6 build)
- `windows-x86_64`, `windows-aarch64`
- `macos-aarch64` (Apple Silicon). From 1.0.15 there is no Intel or universal macOS build, and the box no longer reads a `macos-universal` folder (D147).

From 1.0.15 (D144) the client is a window program only. It is built for `linux-x86_64`, `linux-aarch64`, `linux-armv7`, Windows and macOS. Only the command-line client of 1.0.14 asks for `linux-armv6`, `linux-riscv64` and the `-headless` keys. No 1.0.15 build exists for them. These names are not the names of the build folders. `dist/<variant>/bin/windows-x64/` is published as `windows-x86_64` and `windows-arm64/` as `windows-aarch64`.

The client checks GitHub at start, after the first connection and every 24 hours. With *Preferences → Updates → Install updates automatically* on (the default), it installs a signed release from GitHub by itself (D170). It also asks the box that it is connected to. It installs a build from the box only after *Help → Install update* and a confirmation. *Help → Check for a newer version* checks immediately (docs/CLIENT.md). A 1.0.14 viewer asks the same way (*Help → Check for a newer version*) and gets the client that the box offers.

From 1.0.15, **the box also gets the clients itself**. This occurs when a client older than the newest client release checks, and the box keeps no build as new for that platform (D179). Then the box downloads that release for the platform from GitHub. It looks for the newest release at most every 6 hours, in the repository that it updates itself from (System → Maintenance → *Update TapKVM*). While that is turned off, it downloads nothing. The box checks `SHA256SUMS` against its signature with the update keys of the box, then the archive against `SHA256SUMS`.

The box keeps the client here and offers it on the next check of the client.

- The box gets only the platforms that a client asked for.
- It never replaces an uploaded build that is as new or newer.
- It tries a failed download again after an hour. It writes to the audit trail (`update.viewer_fetch`) only when the result changes.

A client installed from a .deb or .rpm does not replace itself. For a release from GitHub, it puts the checked package in Downloads and shows the command to install it (`sudo apt install <file>`, or dnf). System → Maintenance → *Monitoring & client updates* lists what is published.

**Phones and tablets:** the Android app gets its updates from GitHub only ([ANDROID.md](ANDROID.md)). The app for iPhone and iPad does not look for updates ([IOS.md](IOS.md)).

## Your own TLS certificate

System → Maintenance → *TLS certificate*: paste a certificate chain and key (e.g. from `tailscale cert`), **Install & restart**. **Back to self-signed** restores the original. Apps then show a "certificate changed" warning with **Accept** / **Reject** (D41). Compare the new fingerprint with the dashboard.

## Fault isolation

| Symptom | Check |
|---|---|
| Anything hardware | Run `sudo /opt/tapkvm/src/scripts/device/check.sh` on the device (read-only, `~/tapkvm/…` when it was deployed without passwordless sudo). It checks cable/overlay/driver, which control node is used (D42), HDMI mode, encoder, CMA, power, clock. `--capture` grabs 30 test frames (stop `tapkvm-server` first). |
| *No signal* forever | `v4l2-ctl --query-dv-timings` (should print 1920/1080). Is the ribbon seated and oriented? `dmesg \| grep -i -e tc358743 -e unicam`. Is the overlay present in `config.txt`? Try another HDMI source. HDCP-protected content shows black (it cannot be captured). |
| Low fps / stutter | `vcgencmd get_throttled` must be `0x0` (power supply!). Dashboard → CPU (temperature). Wi-Fi signal (dBm) on Dashboard. Lower Settings → Video & audio → Video quality → *Uplink budget for all viewers*. |
| Viewers lagging | Dashboard → Connected viewers shows *lagging* / skipped frames. After 3 s, the viewer gets the light stream if there is a second stream. If not, the quality goes down for all viewers. The column *Stream* shows the reason. |
| Cannot reach the web GUI | `sudo systemctl status tapkvm-server`, `sudo tapkvm-server admin status`. If the Wi-Fi has a problem, the setup hotspot appears after 2 min. |
| Lost admin password | `sudo tapkvm-server admin user passwd <name>` (`admin user list` shows the names) |
| Authenticator code rejected, clock banner shown | The Pi's clock is off. Sign in again from a browser with the correct time: the code is checked at your browser's time and the clock is corrected (D40). |
| Lost authenticator | Sign in with a **recovery code**, or `sudo tapkvm-server admin totp reset <name>` |
| "probably HDCP-protected" | Turn HDCP off on the source (many set-top boxes/consoles have a setting), or use another source. TapKVM cannot capture protected content. |
| Alerts do not arrive | Settings → Integrations → Alerts & log forwarding → **Send test alert** shows curl's error. Check DNS/Internet from the Pi (`curl -I https://ntfy.sh`). |
| Locked out of SSH *and* TOTP | By design there is no back door (D29): re-flash, run setup, restore a backup with a known admin. |
| "certificate changed" in a client | Expected after a reinstall without restoring the backup, or a new certificate. Compare the new fingerprint with the dashboard, then **Accept** in the app. If you did not change anything on the server, **Reject** and investigate. |
| Home Assistant camera unavailable | Settings → Integrations → Home Assistant shows *camera on :8554*? Login revoked? Generic Camera set to **TCP** + **digest**? Picture breaks up in a phone app: switch the app to RTSP over TCP. From the HA host: `ffprobe -rtsp_transport tcp rtsp://user:pass@<pi>:8554/stream`. Too many wrong logins block that address for 10 min. |
| Home Assistant status card missing | The card shows the MQTT error (wrong password, broker unreachable). Check the MQTT integration is set up in HA and the discovery prefix is `homeassistant`. |
| The Pi restarted by itself during an update (1.0.13 and older) | The hardware watchdog was re-armed mid-update. From 1.0.14 the installer only writes the watchdog setting and asks for a reboot (D142). Check after that reboot: `systemctl show -p RuntimeWatchdogUSec` (60s when TapKVM set it). The previous boot's log: `journalctl -b -1 -n 50` |
| "database … failed verification, so TapKVM loaded the previous generation" in the log | A save was cut off (power loss). TapKVM loaded the previous save and kept the damaged file as `tapkvm.db.corrupt-<time>` in the data folder. Nothing to do unless settings are missing: then restore the latest backup (System → Storage & backup → *Backups* → *Restore from a file*, § Backups above). From 1.0.14 a cut-off save no longer causes this (D142) |
| "USB not connected to the source" with the cable in | The source switched its USB port off after this device restarted. Unplug and replug the cable (the Pi Zero's *USB* port, not *PWR*) or restart the source |
| A page or a recording says *folder not answering* | A network share whose server is off or unreachable (an NFS hard mount can wait for minutes). TapKVM stops waiting for that folder after 3 s, so the other pages and the video keep working. Start the server of the share again. Or, when nothing uses the share, remove it under System → Storage & backup → *Network shares*. |
| *not writable by the tapkvm user* when choosing a folder on a share | The service account cannot write there. NFS: the server maps root to nobody (`root_squash`), so TapKVM cannot take the folder over. Export it with `all_squash,anonuid=<uid>,anongid=<gid>` (the message names the numbers). Or make it writable for that uid. SMB/CIFS: mount it with `uid=<uid>,gid=<gid>`. |
| Need everything for a bug report | System → Maintenance → Diagnostics & power → **Download diagnostics** (versions, hardware including the full inventory as `hardware.json`, video, network, dmesg, journal, full event log). |

## Folders outside the defaults (D106)

The service runs in a systemd sandbox that may write only `/var/lib/tapkvm`, `/media`, `/mnt` and `/run/media`. If `server.data_dir` or `kvm.media_dir` in `/etc/tapkvm/config.toml` points somewhere else, run as root:

```bash
sudo tapkvm-server writable-paths --install
sudo systemctl restart tapkvm-server
```

The installer does this for you. `tapkvm-server writable-paths` (without `--install`) lists the folders. At start, the server records `system.folder_not_writable` in the audit trail for any configured folder that it cannot write.
