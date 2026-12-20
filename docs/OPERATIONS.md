# Operating TapKVM

## Daily use

| Task | Where |
|---|---|
| See input / stream / viewers / power / storage | Dashboard (the admin page) |
| Watch in the browser (admins) | Live preview |
| Add a client device (the TapKVM app) | Clients & users → Add client (password + pairing code / QR) |
| Kick a viewer, revoke a device | Dashboard → Connected viewers; Clients & users → Devices |
| Change quality behaviour | Settings → Video & audio → Video quality (automatic by default, D17) |
| Logs (complete), audit trail | Logs & audit (live, search, download) |
| SSH keys, Linux users, files, backup, update | System / Files (needs elevation, D30) |

## The admin CLI (on the Pi, over SSH)

User and access commands (add, delete, password, role, groups, enable/disable, authenticator reset) need root, like other security changes (G15).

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
sudo tapkvm-server admin device list | device revoke 7
sudo tapkvm-server admin pair living-room-tv                # 6-digit code + QR in the terminal
sudo tapkvm-server admin kvm status                         # what plays keyboard/mouse, is it ready, serial ports present
sudo tapkvm-server admin kvm test                           # ask an external adapter whether it is there (D72)
sudo tapkvm-server admin config set console.enabled=1 console.port=/dev/ttyUSB0 console.baud=115200   # serial console of the source (D76); open it in the admin page
sudo tapkvm-server admin firewall status                    # on/off, which ports are open and why
sudo tapkvm-server admin firewall on                        # also: off; asks you to press Enter to keep it
sudo tapkvm-server admin firewall allow 8080/tcp --from 192.168.1.0/24 --note "my service"   # deny 8080/tcp closes it
sudo tapkvm-server admin power status                       # is the source on; which actions are set up (D75)
sudo tapkvm-server admin power wake                         # also: press, force-off, reset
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
The group names and what each allows are on the admin page under Clients & users → Permission groups (built in: Viewer, Operator, Auditor, Administrator, Security officer, User manager, System administrator, Remote desktop user).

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
- Values are checked when you `set`; cross-setting rules (e.g. idle time ≤ session length) when you `commit`. Nothing is written unless everything passes.
- Security-relevant settings (sign-in times, encryption, unencrypted LAN video, remote control, time sources, log forwarding, alert destinations) can only be committed by **root**.
- A running server applies changes at once (pipeline, EDID, remote control, session times, cipher, system log, NTP); a stopped one on its next start.
- Every change is one audit entry (`settings.change`, old → new; secrets never shown). Staged changes live in RAM (`/run/tapkvm`) until committed.
- The older `admin settings` / `settings set` still work (same rules).

- Add `--json` to any command for script-friendly output.
- With the server **stopped**, the same commands edit the database file directly and flush it with verification.
- While it's **running**, they always go through the server. Editing the file underneath it is refused, because the server's RAM copy would overwrite those edits.

**Other helpers:**
```bash
tapkvm-server pipeline              # the exact GStreamer commands this device would run
tapkvm-server edid --profile 1080p30   # the EDID written to the C790
tapkvm-server fingerprint           # TLS certificate fingerprint
```

## How TapKVM keeps the stream alive (what you'll see in the log)

| Situation | What happens | Log |
|---|---|---|
| Short frame gap (>0.7 s) | Viewers keep the last frame with "Buffering…"; audio pauses | `warn input unstable` |
| No frames for 3 s / pipeline died | **Recovery ladder:** restart pipeline (×2) → HDMI rescan (EDID re-write = re-plug) → disable zero-copy → reload capture drivers → repeat with backoff ≤ 30 s | `warn video input failure #n …`, `error … keeps failing after 5 attempts` |
| Cable unplugged / source off | "No HDMI signal" on viewers; checks every 1 s, rescans every 30 s, reloads drivers after 5 min | `warn HDMI input lost`, `error … still unavailable after 60 s` |
| Source resolution changes | Pipeline restarts with new settings; viewers reset their decoder | `info HDMI source mode changed` |
| 1080p30 can't be sustained on 2-lane CSI | Switches EDID to 1080p25 and remembers it (D3) | `warn … switching EDID to 1080p25` |
| Many viewers / weak Wi-Fi | Bitrate, then 720p, then 720p30; steps back up when viewers leave or Wi-Fi recovers | `info quality level a -> b (reason …)` |
| Audio wires disconnected | "No audio" on viewers; re-probed every 5 s | `info audio unavailable …` / `info audio started` |
| Wi-Fi drop | Reconnect after 30 s, radio restart after 60 s, setup hotspot after 2 min | `netd: Wi-Fi disconnected …` |
| Wi-Fi chip hung (says connected, nothing gets through) (D61) | Router pinged every 30 s (only once it has answered this boot); after 90 s without an answer, or as soon as the chip stops answering, the Wi-Fi driver is reloaded; still broken after 5 min → reboot, at most 3 times a day. All in the audit trail as actor `system` | `netd: Wi-Fi chip not answering …`, audit `wifi.driver_reload`, `system.auto_reboot` |
| Signal locked but no picture | After 2 "no frames" failures the dashboard and viewers show **"probably HDCP-protected"** (G6); unsupported modes (e.g. 1080p60, 4K) and "no signal" get their own text | `warn input diagnosis: …` |
| Server hangs (deadlock, stuck I/O) | systemd watchdog (G1): no health ping for 60 s → service restarted | `journalctl -u tapkvm-server` shows `Watchdog timeout` |
| Under-voltage / throttling | Logged and alerted (G8) | `warn power problem: under-voltage now …` |
| Clock not synchronised | Dashboard banner; corrected automatically from LAN/DHCP NTP, HTTPS time, the last known time or an admin's browser (D40) | `warn clock: …`, `warn system clock corrected by …` |

## Storage and the system disk

- The database (users, devices, settings, logs, audit) lives **in RAM**.
- It's written to `/var/lib/tapkvm/tapkvm.db`:
  - within 10 s of any security change (adjustable 10–120 s, Settings → Device → Storage, D52);
  - every 10 minutes (adjustable 5–60 min);
  - at shutdown;
  - on `admin flush` / **Save to disk now** (Dashboard → Storage & integrity).
- Each write is **hash-verified**, and the previous file is kept as `tapkvm.db.prev`.
- A power cut loses at most ~10 s of account changes or ~10 min of log lines.
- **Corrupted file?** On start, TapKVM loads `tapkvm.db.prev`, keeps the damaged file as `tapkvm.db.corrupt-<time>`, and logs an error.
- **Retention:** the log keeps 90 days (max 100,000 events) and the audit trail keeps 1 year (`[logging]` in the config).
- **SSD or NVMe instead of an SD card (D134):** the installer leaves the journal, `/tmp` and swap as the system set them up; only the database's write schedule above applies.
- **Before a reboot (D142):** the admin page's *Reboot device* and *Restart service* first write the request to the audit trail and save the database and event log to disk; if that save fails they refuse and say why (reboot from SSH if you accept the loss). Stopped by systemd for any reason, the server records `server.stop` and saves again; its log says `saved to the system disk before stopping`.
- **System journal:** in RAM by default (`journalctl -u tapkvm-server`); TapKVM's own log isn't. Before any reboot or shutdown (the admin page, a job, the Wi-Fi self-repair, or `reboot` over SSH) the root helper copies this boot's journal to `/var/lib/tapkvm/system-log/before-<reboot|shutdown>-<time>.log` (the newest three are kept) and syncs the disks (D142). Settings → Device → Storage can keep it on the system disk instead (written every 5–60 min, capped at 16–256 MB): useful as SOC 2 evidence of system events across reboots. The setting is the file `/etc/systemd/journald.conf.d/tapkvm-zz-storage.conf`; re-running the installer keeps it.

## Time

The Pi has no battery-backed clock. TapKVM fixes it automatically (D40); a clock synchronised by NTP is never overridden:
1. **NTP** via the client that runs: systemd-timesyncd (drop-in `/etc/systemd/timesyncd.conf.d/50-tapkvm.conf`) or chrony (`/etc/chrony/sources.d/tapkvm.sources`, reloaded with `chronyc reload sources`). With ntpd, ntpsec or no NTP client, Settings → Device → Time says so and HTTPS time still corrects the clock. Each server is listed once, whatever its letter case (a router that also announces itself over DHCP included); a list saved with repeats from an older version is cleaned once, and the clean-up is in the audit trail. Internet servers are preferred: your own (Settings → Device → Time → *Extra NTP servers*), then the public pool, then the NTP servers your router announces (DHCP), then the router itself. If no internet server answers within 20 s, TapKVM tries **only the local network** for 15 s. After a local-only sync it checks every 10 minutes whether the internet is reachable (a TCP connection to an HTTPS time source, no data sent) and, if so, syncs from the internet again.
2. **HTTPS time** when NTP is unreachable: the `Date` header of several sites (default Cloudflare, Google, Apple), each listed once. Applied when at least two agree within 3 s.
3. **Never backwards:** after a power cut the clock is moved forward to the last trusted time saved in the database.
4. **Your browser:** signing in to the web GUI sends the browser's time; while the Pi's clock is untrusted it is used to check your authenticator code and to set the clock. Or press **Set clock from this browser** (Settings → Device → Time).

**Forced NTP sync at boot and every hour:** TapKVM refreshes the NTP server list, restarts timesyncd so it queries at once, and waits up to 20 s for the kernel to report the clock synchronised (log: `NTP sync (boot): synchronised`, or a warning and an immediate HTTPS-time attempt). Between those, timesyncd keeps polling on its own.

Settings → Device → Time shows the server time, the difference to your browser, and the last correction. **Sync now** does the same forced NTP sync and tries HTTPS time once if NTP isn't synchronised. Log lines: `warn system clock corrected by +N s (source: …)`; audit action `clock.set`.

## Alerts, log forwarding, metrics

- **Alerts (Settings → Integrations → Alerts & log forwarding):** webhook (JSON), ntfy topic, and/or e-mail via SMTP. Errors plus Wi-Fi-fallback, power and clock warnings are sent; "all warnings" is optional. Batched for 10 s, each message at most once per 30 min, at most 20 batches per hour, retried every minute while offline. **Send test alert** shows per-channel results.
- **Remote syslog:** `host[:port]` (UDP, RFC 5424, facility local0). Everything in the operational log, including audit lines, at the chosen level.
- **Prometheus:** System → Maintenance → *Monitoring & client updates* → **New metrics token**, then scrape `https://<pi>/metrics` with `Authorization: Bearer <token>` (skip TLS verification or pin the certificate). Metrics: `tapkvm_up`, `tapkvm_input_state{state}`, `tapkvm_input_fps`, `tapkvm_viewers`, `tapkvm_quality_level`, `tapkvm_power_problem`, `tapkvm_temperature_celsius`, `tapkvm_db_flush_error`, `tapkvm_clock_ok`, `tapkvm_recording`, …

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
4. VLC: *Network* / *Open network stream* → paste → play. It works with VLC's default settings (UDP). On weak Wi-Fi, switch VLC to TCP for fewer glitches: Android *Settings → Advanced → RTP over RTSP (TCP)*; iOS *Settings → Network → RTP over RTSP (TCP)*.
5. To remove a phone's access, revoke its login.
- Revoke a login in the same card: it stops working at once and its stream ends. The dashboard's viewer list shows Home Assistant as a viewer while it watches.

**Status card (MQTT):**
1. In Home Assistant, install the **Mosquitto broker** add-on and the **MQTT** integration; create a Home Assistant user for TapKVM (Settings → People → Users), e.g. `tapkvm`.
2. In TapKVM: broker `homeassistant.local` (or its IP), port 1883, that user and password, tick **Send status to Home Assistant**, save. The card shows **MQTT connected**.
3. A device **"TapKVM <name>"** appears in Home Assistant with: HDMI input, HDMI signal, resolution, watching now, audio, recording; diagnostics: temperature, power problem, Wi-Fi signal.
4. Optional: **Allow control from Home Assistant** adds a *Recording* switch and a *Rescan HDMI input* button. Every use is in the audit trail as `homeassistant`.
- Example automation: *When "HDMI signal" turns off for 1 minute → notify my phone.*

## Recording

- Dashboard → **Start recording**, or System → Storage & backup → *Recordings* (where, sub-folder, optional time limit).
- Files are Matroska (`.mkv`, H.264 + Opus, copied without re-encoding; plays in VLC, mpv, ffmpeg). A new file starts on every pipeline restart (resolution or quality change) and every 30 min.
- **Not on a disk that wears without asking:** a folder on the system disk when that is an SD card, eMMC or of unknown kind asks the admin to accept the wear risk first. The answer is remembered per folder until it is reset under Settings → Security → *Accepted risks* (D142). Prefer another drive (USB stick under `/media` or `/mnt`; mount it so user `tapkvm` can write, e.g. `uid=tapkvm` for FAT/exFAT), a network share, or the RAM folder (`/run/tapkvm-server/recordings`, max 100 MB unless a larger cap is accepted, lost at reboot). Recording stops when less than 200 MB are free.
- Snapshots: **Snapshot (PNG)** in Live preview, or **P** in the desktop client.

## Backups and moving to a new SD card

Backups are **encrypted** files (`.tapkvmbak`, AES-256-GCM, D107). They contain users, devices, settings, the audit trail, the TLS certificate, config, Wi-Fi profiles and the SSH policy.

1. **Set a recovery passphrase first:** System → Storage & backup → *Backups* → *Set passphrase*. This device opens its own backups by itself; a new SD card or another device needs the passphrase. Keep it in a password manager: it can't be shown again.
2. **Make backups:**
   - *Back up now* makes one in the background; it appears in the list when done and stays until you delete it.
   - The **schedule** (daily or weekly, keep the newest N) writes into the same folder. Scheduled backups older than 90 days are deleted; the newest is always kept.
   - All backups go to the folder chosen under *Schedule* (a USB drive or network share is best); until one is chosen, this device's own storage.
   - The dashboard reminds you when there has been no backup for 30 days.
3. **Take one off the box:** *Download* in the list (elevated). The file stays encrypted.
4. **On the new card:** run the installer, sign in with the new admin, then System → Storage & backup → *Backups* → *Restore from a file* and give the recovery passphrase. The certificate comes back, so viewers keep their pinned fingerprints.

**How a restore works (D108).** Nothing changes until you confirm:

1. *Check:* the backup is decrypted and unpacked into a root-only folder on the data disk (`<data_dir>/.restore`), every file and its database are checked, and the page shows what it holds: when and where it was made, its Linux accounts, its Wi-Fi profiles, and the hardware settings this device keeps. A backup from an older TapKVM is fine (settings of features added since keep this device's values, D92); one from a *newer* TapKVM is refused: update first. The check needs free space of about four times the backup.
2. *Choose whose accounts:* **keep this device's** (the default): its web accounts, second factors, Linux accounts and hostname stay, so nobody removed since the backup comes back. **Use the backup's** (the default on a fresh install): the backup's web accounts and hostname come back, and its Linux accounts are created again with their SSH keys and sudo rights (never a password: set one on the Linux users page).
3. *Apply:* the service stops, the files it replaces are copied aside, the backup's files are installed one by one, and the service starts. If it isn't answering within 90 s, everything is put back and the audit trail says why.

Either way, everyone is signed out and every paired app must pair again, and Wi-Fi networks from the backup work on any Wi-Fi interface (the hotspot uses this device's). These always stay as they are on this device: the data folder, the capture, audio and USB devices, and the Wi-Fi interface. A prepared restore that isn't applied within an hour is deleted.

Older plain `.tar.gz` backups are no longer restored (D133): only `.tapkvmbak`. Delete any you still have; they aren't encrypted.

## Starting over on a device

`sudo ./scripts/setup-pi.sh --reset` (or from the PC: `scripts/device/deploy.sh USER@DEVICE -- --reset`) removes every TapKVM account, setting, paired app, the audit trail, the TLS certificate and the hotspot password, then installs TapKVM as new. It asks you to type `RESET`. The operating system, its packages, Linux accounts and saved Wi-Fi networks are kept. Take a backup first if you want any of the data (D82).

## Updating

Updates come as one signed file per CPU type, `tapkvm-<version>-<target>.tapkvmpkg`: the server and the installer with its scripts, service files and board/OS profiles (D89). Make one with `cargo xtask bundle --target TRIPLE --binary PATH -o FILE` (`scripts/release.sh` does it for every target; docs/BUILD.md).

- **Admin page:** System → Maintenance → **Update TapKVM**: upload the package, follow the installer log, or *Go back to the previous version*.
- **From GitHub releases (D133):** on the same card, set the repository (`owner/name`). The job *Look for updates on GitHub* (daily; System → Jobs) asks for the newest release; *Download and install* fetches the package built for this device's exact target and installs it with every check below. *install by itself* (off by default) lets the job install it. *Reinstall this version* (D163) shows when the newest release is the one running: it downloads that release again and installs it with the same checks and rollback, for an install with damaged or changed files. A GitHub release must carry the `.tapkvmpkg` files under their usual names (`tapkvm-<version>-<target>.tapkvmpkg`) and be tagged `v<version>`.
- **Installed from a `.deb` or `.rpm` (D134):** update with apt or dnf; the Update card says how TapKVM was installed and refuses update packages and GitHub installs there, because the package manager owns the files.
- **Safety (D134):** a package must match the CPU exactly (no ARMv7 package on a Pi Zero W); only one update job runs at a time; a GitHub release whose install failed and rolled back is not installed by itself again (*Download and install* still can); pre-releases (`1.1.0-rc.1`) sort before their release.
- **Installs that bypass the page** (the installer over SSH, a `.deb` or `.rpm`) are recorded at the next start: audit `version.installed`, and the Update card lists every version change with how it was installed.
- **Command line (root):**
  ```bash
  sudo tapkvm-server admin update apply tapkvm-0.2.0-arm-unknown-linux-musleabihf.tapkvmpkg
  sudo tapkvm-server admin update status      # installed/previous release, last update, log
  sudo tapkvm-server admin update rollback    # back to the previous release (asks first)
  sudo tapkvm-server admin update keys        # signing keys this device trusts
  ```
- **What happens:**
  1. The package is checked: signature against `/etc/tapkvm/update-keys/`, every file's SHA-256, no path that leaves its folder, CPU type, and not older than the running version (`--allow-downgrade` on the command line overrides that).
  2. It is unpacked into `/opt/tapkvm/releases/<version>-…/`; a copy of the database is kept with the release being left.
  3. A separate systemd job (`tapkvm-update-<time>`) runs the new release's installer, then waits up to 2 minutes for TapKVM to answer.
  4. If it doesn't: the database copy is put back and the previous release is reinstalled. Audit entries made in between are added again at start, so none are lost.
  5. The current and previous release are kept; older ones are removed. Logs: `/var/log/tapkvm-update/`.
- **Shell, without a package:** `sudo ./scripts/setup-pi.sh --binary ./tapkvm-server --skip-packages` (keeps data). The next package update then records what is installed as the release to go back to.

## Scheduled restarts

The jobs *Restart the device every day* and *every week* (System → Jobs, both off by default, D133) restart the whole device between 03:00 and 05:00 local time. They never restart a device that started less than an hour ago, never with an untrusted clock, and the first restart comes a full day or week after turning the job on. Each restart is in the audit trail (`system.reboot`). Like *Reboot device*, a restart job first notes the run and saves the database and event log to the system disk; a scheduled restart whose save fails does not restart (the run shows as failed with the reason), and *Run now* asks you to accept the risk of restarting unsaved.

Clock jumps don't double or skip scheduled work: once the server has run a job (or made a scheduled backup) itself, the next run waits for a full period of real time, measured on a clock the wall clock can't move, so a clock set an hour or a day forward or back (or a year ahead and then corrected) neither runs it again early nor holds it back. Nothing runs on a schedule while the clock is untrusted, scheduled backups included.

## Updating clients

Publish builds on the Pi under `/var/lib/tapkvm/clients/<platform>/tapkvm-client[.exe]` (the Files tab, or `scp`), optionally with a `VERSION` file (default: the server's version). Platforms: `linux-x86_64`, `linux-aarch64`, `linux-armv6` (Pi Zero/Zero W/1; runs on every 32-bit ARM), `linux-armv7` (32-bit ARMv7: Pi 2/3/4 on a 32-bit OS, many SBCs), `linux-riscv64` (an existing `linux-arm` folder is read as the ARMv6 build), `windows-x86_64`, `windows-aarch64`, `macos-aarch64` (Apple Silicon; from 1.0.15 there is no Intel or universal macOS build and the box no longer reads a `macos-universal` folder, D147). From 1.0.15 (D144) the client is a window program only and is built for `linux-x86_64`, `linux-aarch64`, `linux-armv7`, Windows and macOS; `linux-armv6`, `linux-riscv64` and the `-headless` keys are asked for only by 1.0.14's command-line client, and no 1.0.15 build exists for them. These names are not the build folders': `dist/<variant>/bin/windows-x64/` is published as `windows-x86_64` and `windows-arm64/` as `windows-aarch64`. In the client: *Help → Check for a newer version*, then *Help → Install update* (the client also asks after connecting). A 1.0.14 viewer asks the same way (*Help → Check for a newer version*) and gets the 1.0.15 client. **From 1.0.15 the box also gets them itself:** when a client older than the box checks and no build as new as the box is kept for its platform, the box downloads its own version's client for that platform from the release on GitHub, from the repository it updates itself from (System → Maintenance → *Update TapKVM*; nothing while that is turned off) (`SHA256SUMS` checked against its signature with the box's update keys, then the archive against `SHA256SUMS`), keeps it here and offers it on the client's next check. Only platforms a client asked for are fetched; an uploaded build as new or newer is never replaced; a failed download is tried again after an hour, and written to the audit trail (`update.viewer_fetch`) only when the outcome changes. Clients installed from a .deb or .rpm are told to update with their package manager (`sudo apt install ./tapkvm-client_<version>_<arch>.deb`, or dnf). System → Maintenance → *Monitoring & client updates* lists what is published.

## Your own TLS certificate

System → Maintenance → *TLS certificate*: paste a certificate chain and key (e.g. from `tailscale cert`), **Install & restart**. **Back to self-signed** restores the original. Apps then show a "certificate changed" warning with **Accept** / **Reject** (D41); compare the new fingerprint with the dashboard.

## Troubleshooting

| Symptom | Check |
|---|---|
| Anything hardware | Run `sudo /opt/tapkvm/src/scripts/device/check.sh` on the device (read-only; `~/tapkvm/…` when it was deployed without passwordless sudo): cable/overlay/driver, which control node is used (D42), HDMI mode, encoder, CMA, power, clock. `--capture` grabs 30 test frames (stop `tapkvm-server` first). |
| *No signal* forever | `v4l2-ctl --query-dv-timings` (should print 1920/1080); ribbon seated and oriented? `dmesg \| grep -i -e tc358743 -e unicam`; overlay present in `config.txt`? Try another HDMI source. HDCP-protected content shows black (can't be captured). |
| Low fps / stutter | `vcgencmd get_throttled` must be `0x0` (power supply!); Dashboard → CPU (temperature); Wi-Fi signal (dBm) on Dashboard; lower Settings → Video & audio → Video quality → *Uplink budget for all viewers*. |
| Viewers lagging | Dashboard → Connected viewers shows *lagging* / skipped frames; quality steps down automatically after 3 s. |
| Can't reach the web GUI | `sudo systemctl status tapkvm-server`; `sudo tapkvm-server admin status`; on Wi-Fi trouble the setup hotspot appears after 2 min. |
| Lost admin password | `sudo tapkvm-server admin user passwd admin` |
| Authenticator code rejected, clock banner shown | The Pi's clock is off. Sign in again from a browser with the correct time: the code is checked at your browser's time and the clock is corrected (D40). |
| Lost authenticator | Sign in with a **recovery code**, or `sudo tapkvm-server admin totp reset admin` |
| "probably HDCP-protected" | Turn HDCP off on the source (many set-top boxes/consoles have a setting), or use another source. TapKVM can't capture protected content. |
| Alerts don't arrive | Settings → Integrations → Alerts & log forwarding → **Send test alert** shows curl's error; check DNS/Internet from the Pi (`curl -I https://ntfy.sh`). |
| Locked out of SSH *and* TOTP | By design there is no back door (D29): re-flash, run setup, restore a backup with a known admin. |
| "certificate changed" in a client | Expected after a reinstall without restoring the backup, or a new certificate. Compare the new fingerprint with the dashboard, then **Accept** in the app. If you didn't change anything on the server, **Reject** and investigate. |
| Home Assistant camera unavailable | Settings → Integrations → Home Assistant shows *camera on :8554*? Login revoked? Generic Camera set to **TCP** + **digest**? Picture breaks up in a phone app: switch the app to RTSP over TCP. From the HA host: `ffprobe -rtsp_transport tcp rtsp://user:pass@<pi>:8554/stream`. Too many wrong logins block that address for 10 min. |
| Home Assistant status card missing | The card shows the MQTT error (wrong password, broker unreachable). Check the MQTT integration is set up in HA and the discovery prefix is `homeassistant`. |
| The Pi restarted by itself during an update (1.0.13 and older) | The hardware watchdog was re-armed mid-update. From 1.0.14 the installer only writes the watchdog setting and asks for a reboot (D142); check after that reboot: `systemctl show -p RuntimeWatchdogUSec` (60s when TapKVM set it). The previous boot's log: `journalctl -b -1 -n 50` |
| "database … failed verification; loaded previous generation" in the log | A save was cut off (power loss). TapKVM loaded the previous save and kept the damaged file as `tapkvm.db.corrupt-<time>` in the data folder. Nothing to do unless settings are missing: then restore the latest backup (System → Storage & backup → *Backups* → *Restore from a file*, § Backups above). From 1.0.14 a cut-off save no longer causes this (D142) |
| "USB cable to the HDMI source not detected" with the cable in | The source switched its USB port off after this device restarted. Unplug and replug the cable (the Pi Zero's *USB* port, not *PWR*) or restart the source |
| A page or a recording says *folder not answering* | A network share whose server is off or unreachable (an NFS hard mount can wait for minutes). TapKVM gives up on that folder after 3 s so the other pages and the video keep working; bring the server back, or remove the share under System → Storage & backup → *Network shares* once nothing uses it. |
| *not writable by the tapkvm user* when choosing a folder on a share | The service account can't write there. NFS: the server maps root to nobody (`root_squash`), so TapKVM can't take the folder over; export it with `all_squash,anonuid=<uid>,anongid=<gid>` (the message names the numbers) or make it writable for that uid. SMB/CIFS: mount it with `uid=<uid>,gid=<gid>`. |
| Need everything for a bug report | System → Maintenance → Diagnostics & power → **Download diagnostics** (versions, hardware including the full inventory as `hardware.json`, video, network, dmesg, journal, full event log). |

## Folders outside the defaults (D106)

The service runs in a systemd sandbox that may write only `/var/lib/tapkvm`, `/media`, `/mnt` and `/run/media`. If `server.data_dir` or `kvm.media_dir` in `/etc/tapkvm/config.toml` points somewhere else, run as root:

```bash
sudo tapkvm-server writable-paths --install
sudo systemctl restart tapkvm-server
```

The installer does this for you; `tapkvm-server writable-paths` (without `--install`) lists the folders. At start the server records `system.folder_not_writable` in the audit trail for any configured folder it can't write.
