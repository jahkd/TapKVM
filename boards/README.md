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
5. Each module in `[capture] modules` is a capture driver detection must
   recognise as the profile's `backend` (the TC358743 bridge aside). The test
   `every_board_profile_maps_to_a_pipeline` (`crates/tapkvm-server/src/pipeline/backend.rs`)
   checks it, and that the backend has golden pipelines; a driver it doesn't
   know yet goes in its `DRIVERS` table with the name `v4l2-ctl --info` reports
   on the board (D156).
6. If the board needs a capture path or encoder TapKVM doesn't have yet, that is
   code: `crates/tapkvm-server/src/pipeline/` (backend.rs, encoder.rs, video.rs)
   and the golden pipeline snapshot.
7. Set `status = "untested"` until someone has run `scripts/pi-check.sh` and
   `scripts/pi-smoke.sh` on the real board; then `tested`, and add what you
   learned to `QUIRKS.md` and the table in `docs/HARDWARE.md`.

## Verifying a board (from `untested` to `tested`, D136)

A profile written from documentation says `status = "untested"`, and values
nobody has seen on the board carry `UNVERIFIED` in their comment. The page
says so (Dashboard → System, "Board profile"), and a test refuses a profile
marked `tested` that still has an `UNVERIFIED` value. To verify one:

1. Install TapKVM on the board (`scripts/setup.sh`), then on the board:
   `tapkvm-server board show` must print **this** profile (not `generic/*`),
   `tapkvm-server os runtime` must list no problem, and `tapkvm-server hardware`
   shows the TPM, clock and crypto instructions it found.
2. Copy the real files into `fixtures/`: `model` (as in step 2 above), and the
   outputs the profile relies on (`lsmod`, `aplay -l`, `v4l2-ctl --list-devices`,
   `gpioinfo` for `[gpio]`), so the tests keep matching what the board reports.
3. From the PC: `scripts/pi-check.sh user@board` (capture, encoder, sound,
   temperature, power) and `scripts/pi-smoke.sh user@board` (a viewer receives
   and decodes video). Both must pass; note the frame rate and bitrate reached.
4. Each `UNVERIFIED` value: check it on the board (a GPIO line with a meter or
   an LED, the UART with a serial adapter, `max_fps_1080` with step 3 at
   1080p), then fix the value and remove the mark. A value you can't check stays
   marked and the profile stays `untested`.
5. Set `status = "tested"`, add what you learned to `QUIRKS.md`, update the
   board's row in `docs/HARDWARE.md`, and run `cargo test -p tapkvm-server board::`.

## Recommended limits (`[video]`)

| Key | Meaning |
|---|---|
| `max_fps_1080` | Highest frame rate at 1080p the board manages (0 = the encoder's; it only ever lowers the encoder's limit, D134) |
| `max_bitrate_kbps` | Recommended top bitrate (D133); the quality levels are scaled down to it. 0 or absent = no limit. Set it for boards that struggle to encrypt and send the stream (Pi Zero W 2500, Zero 2 W 4000, Pi 3 5000) |
| `max_fps` | Highest frame rate at any size (0 or absent = the encoder's) |

## Suggested pins (`[gpio]`, `[serial]`, D134)

Optional. Shown under *Settings → Remote control*; nothing is used until the admin saves it.

```toml
[gpio]
power_button = { chip = "pinctrl-bcm2835", line = 17, pin = "pin 11 (GPIO17)" }
reset_button = { chip = "pinctrl-bcm2835", line = 27, pin = "pin 13 (GPIO27)" }
power_led = { chip = "pinctrl-bcm2835", line = 22, pin = "pin 15 (GPIO22)" }

[serial]
uart = "/dev/serial0"
pins = "pins 8 (TX) and 10 (RX)"
note = "enable_uart=1 and no serial console (raspi-config)"
```

`chip` is the chip's label as `gpiodetect` prints it in brackets (preferred: it
doesn't change between kernels) or `gpiochipN`; `line` is the offset on that chip.
Choose pins that are free at boot (no boot straps, no default function). A test
checks that the values are valid and that no line is suggested twice.

## Rules

- Manifests are data. No shell, no paths outside this tree. Values that reach a
  command line (module names, overlays) are restricted to letters, digits and
  `_-*,=` by a test; an extlinux overlay is a `.dtbo` path, so it may also have
  `/`, `.` and `+`.
- Boot settings (`[install] boot_config`, `overlays`, `gpu_mem`) are written by
  `tapkvm-server board boot-config --apply` for all three methods
  (`rpi-config-txt`, `armbian-env`, `extlinux`), idempotent and keeping every
  other line. Run it without `--apply` to see what it would change.
- `sudo tapkvm-server board set vendor/board` saves the board in config.toml
  (`[board] id`), so the installer and every service use the same profile;
  `board show` says whether it came from TAPKVM_BOARD, config.toml or detection.
- `deny_unknown_fields`: a typo in a key fails the build's tests, it isn't ignored.
- The code *probes first* (capture device, encoder, the Wi-Fi interface's
  driver). The profile is what to expect and what can't be probed.
