# Boards

One directory per board: `boards/<vendor>/<board>/`. Everything TapKVM knows about
a particular board is here, not spread through the code (DECISIONS.md D69).
A device is a **board** plus an **operating system**; the OS side is in
[`distros/`](../distros/README.md).

```
boards/<vendor>/<board>/
  board.toml     what the board is and needs (read by the server and the installer)
  QUIRKS.md      things learned on real hardware (optional, but write them down)
  fixtures/      files copied from a real board, used by the tests
    model        /proc/device-tree/model
```

`tapkvm-server board list` prints every profile, `tapkvm-server board show` the one
this machine matches, `tapkvm-server board env` the values the installer uses.

## What works without a profile

An unlisted board gets `generic/linux`: a USB HDMI grabber (or whatever V4L2
device you configure), the encoder GStreamer finds, no boot-config changes, no
remote keyboard/mouse. So a profile is needed only for what can't be probed:
device-tree overlays, which USB port can act as a device, which modules to
reload when capture or Wi-Fi hangs.

## Adding a board

1. `cp -r boards/TEMPLATE boards/<vendor>/<board>` and edit `board.toml`.
   Every field is explained in the file. Leave out what you don't know: the
   defaults are safe ("not supported", "none").
2. On the board: `tr -d '\0' < /proc/device-tree/model > fixtures/model`
   (PCs have no such file; they match by DMI instead).
3. `[match] model` must be specific enough that your fixture picks *your*
   directory: the longest matching text wins. Run
   `cargo test -p tapkvm-server board::` — it checks every manifest and fixture.
4. Kernel modules you list are protected from unloading on **every** board
   (the union is used, so a wrong detection can't remove protection). The test
   `golden_protected_modules` will show your additions; regenerate with
   `TAPKVM_REGEN_GOLDEN=1 cargo test -p tapkvm-server golden`.
5. If the board needs a capture path or encoder TapKVM doesn't have yet, that is
   code: `crates/tapkvm-server/src/pipeline/` (backend.rs, encoder.rs, video.rs)
   and the golden pipeline snapshot.
6. Set `status = "untested"` until someone has run `scripts/pi-check.sh` and
   `scripts/pi-smoke.sh` on the real board; then `tested`, and add what you
   learned to `QUIRKS.md` and the table in `docs/HARDWARE.md`.

## Recommended limits (`[video]`)

| Key | Meaning |
|---|---|
| `max_fps_1080` | Highest frame rate at 1080p the board's encoder manages |
| `max_bitrate_kbps` | Recommended top bitrate (D133); the quality levels are scaled down to it. 0 or absent = no limit. Set it for boards that struggle to encrypt and send the stream (Pi Zero W 2500, Zero 2 W 4000, Pi 3 5000) |
| `max_fps` | Highest frame rate at any size (0 or absent = the encoder's) |

## Rules

- Manifests are data. No shell, no paths outside this tree. Values that reach a
  command line (module names, overlays) are restricted to letters, digits and
  `_-*,=` by a test.
- `deny_unknown_fields`: a typo in a key fails the build's tests, it isn't ignored.
- The code *probes first* (capture device, encoder, the Wi-Fi interface's
  driver). The profile is what to expect and what can't be probed.
