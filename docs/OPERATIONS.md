# Operating TapKVM

## Daily use

| Task | Where |
|---|---|
| See input / stream / viewers / power / storage | Web GUI → Dashboard |
| Watch in the browser (admins) | Live preview |
| Add a viewer device | Clients & users → Add client (password + pairing code / QR) |
| Kick a viewer, revoke a device | Dashboard → viewers; Clients & users → Devices |
| Change quality behaviour | Settings → Video quality (automatic by default, D17) |
| Logs (complete), audit trail | Logs & audit (live, search, download) |
| SSH keys, Linux users, files, backup, update | System / Files (needs elevation, D30) |

## The admin CLI (on the Pi, over SSH)

```bash
sudo tapkvm-server admin --help
sudo tapkvm-server admin status                 # server, input, video, audio, viewers, last flush, audit chain
sudo tapkvm-server admin user list
sudo tapkvm-server admin user add alice --role admin        # prints a random password once
sudo tapkvm-server admin user passwd alice                  # new random password, signs out everywhere
sudo tapkvm-server admin user role alice viewer
sudo tapkvm-server admin user disable bob | enable bob | logout bob
sudo tapkvm-server admin totp status alice
sudo tapkvm-server admin totp reset alice                   # lost authenticator
sudo tapkvm-server admin device list | device revoke 7
sudo tapkvm-server admin pair living-room-tv                # 6-digit code + QR in the terminal
sudo tapkvm-server admin audit verify | audit list --limit 50
sudo tapkvm-server admin logs --level warn --limit 100 --grep hdmi
sudo tapkvm-server admin flush                              # write RAM DB to SD now (verified)
sudo tapkvm-server admin settings | settings set quality.auto 0
```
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

## Storage and the SD card

- The database (users, devices, settings, logs, audit) lives **in RAM**.
- It's written to `/var/lib/tapkvm/tapkvm.db`:
  - within 10 s of any security change;
  - every 10 minutes;
  - at shutdown;
  - on `admin flush` / "Save to SD card now".
- Each write is **hash-verified**, and the previous file is kept as `tapkvm.db.prev`.
- A power cut loses at most ~10 s of account changes or ~10 min of log lines.
- **Corrupted file?** On start, TapKVM loads `tapkvm.db.prev`, keeps the damaged file as `tapkvm.db.corrupt-<time>`, and logs an error.
- **Retention:** the log keeps 90 days (max 100,000 events) and the audit trail keeps 1 year (`[logging]` in the config).
- **System journal:** in RAM (`journalctl -u tapkvm-server`). It's lost at reboot; TapKVM's own log isn't.

## Backups and moving to a new SD card

1. System → **Download backup** (elevated). It contains users, devices, settings, the audit trail, the TLS certificate, config, Wi-Fi profiles and the SSH policy.
2. On the new card: run `setup-pi.sh`, sign in with the new admin, then System → **Restore**. The service restarts, and the old accounts and certificate are back, so viewers keep their pinned fingerprints.

## Updating

- **GUI:** System → **Server update**. Upload the `tapkvm-server` binary for this board's target (docs/BUILD.md).
  1. It is test-run first, and installed if that passes.
  2. Both services restart.
  3. After 90 s, if the new server isn't healthy, the previous binary is restored automatically (`journalctl -t tapkvm-update`).
- **Shell:** `sudo ./scripts/setup-pi.sh --binary ./tapkvm-server --skip-apt` (keeps data).

## Troubleshooting

| Symptom | Check |
|---|---|
| *No signal* forever | `v4l2-ctl --query-dv-timings` (should print 1920/1080); ribbon seated and oriented? `dmesg \| grep -i -e tc358743 -e unicam`; overlay present in `config.txt`? Try another HDMI source. HDCP-protected content shows black (can't be captured). |
| Low fps / stutter | `vcgencmd get_throttled` must be `0x0` (power supply!); Dashboard → Device temperature; Wi-Fi signal (dBm) on Dashboard; lower Settings → uplink budget. |
| Viewers lagging | Dashboard → viewers shows *lagging* / skipped frames; quality steps down automatically after 3 s. |
| Can't reach the web GUI | `sudo systemctl status tapkvm-server`; `sudo tapkvm-server admin status`; on Wi-Fi trouble the setup hotspot appears after 2 min. |
| Lost admin password | `sudo tapkvm-server admin user passwd admin` |
| Lost authenticator | `sudo tapkvm-server admin totp reset admin` |
| Locked out of SSH *and* TOTP | By design there is no back door (D29): re-flash, run setup, restore a backup with a known admin. |
| "certificate changed" in a client | The server was reinstalled without restoring the backup. Verify, then `tapkvm-client forget <server>` and add it again. |
| Need everything for a bug report | Logs & audit → **Diagnostics bundle** (versions, hardware, video, network, dmesg, journal, full event log). |
