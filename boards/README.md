# Boards

One directory per board: `boards/<vendor>/<board>/`. All that TapKVM knows about
a board is here, not in different parts of the code (DECISIONS.md D69).
A device is a **board** plus an **operating system**. The OS part is in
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

An unlisted board gets `generic/linux`: a USB HDMI grabber (or the V4L2 device
that you configure) and the encoder that GStreamer finds. It makes no boot-config
changes. Remote keyboard/mouse works if the kernel shows a USB device controller,
or with an adapter. Thus a board needs a profile only for the data that
TapKVM cannot probe. Examples are device-tree overlays, the USB port that can act
as a device, and the modules to load again when capture or Wi-Fi hangs.

## Add a board

1. `cp -r boards/TEMPLATE boards/<vendor>/<board>` and edit `board.toml`.
   The file explains each field. Leave out what you do not know: the
   defaults are safe ("not supported", "none").
2. On the board: `tr -d '\0' < /proc/device-tree/model > fixtures/model`
   (PCs have no such file. They match by DMI.)
3. `[match] model` must be specific enough that your fixture picks *your*
   directory. The longest matching text wins. Run
   `cargo test -p tapkvm-server board::`: it checks every manifest and fixture.
4. TapKVM keeps the kernel modules that you list loaded on **every** board.
   It uses the union, so a wrong detection cannot remove this protection. The test
   `golden_protected_modules` shows your additions. To make the file again, run
   `TAPKVM_REGEN_GOLDEN=1 cargo test -p tapkvm-server golden`.
5. Each module in `[capture] modules` is a capture driver. Detection must
   recognise it as the `backend` of the profile (the TC358743 bridge aside).
   The test `every_board_profile_maps_to_a_pipeline` checks this
   (`crates/tapkvm-server/src/pipeline/backend.rs`).
   It also checks that the backend has golden pipelines.
   Add a new driver to the `DRIVERS` table of that file.
   Use the name that `v4l2-ctl --info` reports on the board (D156).
6. If the board needs a capture path or encoder that TapKVM does not have yet,
   write code: `crates/tapkvm-server/src/pipeline/` (backend.rs, encoder.rs, video.rs)
   and the golden pipeline snapshot.
7. Keep `status = "untested"` until a person runs `scripts/pi-check.sh` and
   `scripts/pi-smoke.sh` on the real board. Then set `tested`, and add what you
   learned to `QUIRKS.md` and the table in `docs/HARDWARE.md`.

## Board verification (from `untested` to `tested`, D136)

A profile written from documentation says `status = "untested"`. Values
that nobody saw on the board have `UNVERIFIED` in their comment. The page
shows "settings from the board's documentation" and the number of these values (Dashboard → System, "Board profile"). A test refuses a profile
marked `tested` that still has an `UNVERIFIED` value. To verify a profile:

1. Install TapKVM on the board (`scripts/setup.sh`). Then, on the board,
   `tapkvm-server board show` must print **this** profile (not `generic/*`).
   `tapkvm-server os runtime` must list no problem, and `tapkvm-server hardware`
   shows the TPM, clock and crypto instructions it found.
2. Copy the real files into `fixtures/`: `model` (as in step 2 above), and the
   outputs the profile relies on (`lsmod`, `aplay -l`, `v4l2-ctl --list-devices`,
   `gpioinfo` for `[gpio]`). Then the tests continue to match what the board reports.
3. On the board, run `sudo scripts/pi-check.sh` (capture, encoder, sound,
   temperature, power). From the PC, run `scripts/pi-smoke.sh user@board` (a
   viewer receives and decodes video). Both must pass. Write down the frame rate and bitrate.
4. Check each `UNVERIFIED` value on the board:
   - a GPIO line with a meter or an LED
   - the UART with a serial adapter
   - `max_fps_1080` with step 3 at 1080p

   Then correct the value and remove the mark. If you cannot check a value,
   it keeps the mark and the profile stays `untested`.
5. Set `status = "tested"`, add what you learned to `QUIRKS.md`, update the
   row of the board in `docs/HARDWARE.md`, and run `cargo test -p tapkvm-server board::`.

## Recommended limits (`[video]`)

| Key | Meaning |
|---|---|
| `max_fps_1080` | Highest frame rate at 1080p that the board can do (0 = the limit of the encoder). It can only make the limit of the encoder lower (D134) |
| `max_bitrate_kbps` | Recommended top bitrate (D133). The quality levels scale down to it. 0 or absent = no limit. Set it for boards that are slow to encrypt and send the stream (Zero 2 W 4000, Pi 3 5000) |
| `max_fps` | Highest frame rate at any size (0 or absent = the limit of the encoder) |

## Suggested pins (`[gpio]`, `[serial]`, D134)

Optional. *Settings → Remote control* shows them. TapKVM uses none of them until the admin saves them.

```toml
[gpio]
power_button = { chip = "pinctrl-bcm2835", line = 17, pin = "pin 11 (GPIO17)" }
reset_button = { chip = "pinctrl-bcm2835", line = 27, pin = "pin 13 (GPIO27)" }
power_led = { chip = "pinctrl-bcm2835", line = 22, pin = "pin 15 (GPIO22)" }

[serial]
uart = "/dev/serial0"
pins = "pins 8 (TX) and 10 (RX)"
note = "setup-pi.sh --serial-adapter sets it up: no serial console, no Bluetooth"
boot = ["enable_uart=1", "dtoverlay=disable-bt"]
```

`serial.level` is the voltage of the pins if it is not 3.3 V: `level = "1.8 V"`. The page then tells the person
to put a logic level converter in each signal wire.

`serial.boot` has the boot settings that `setup-pi.sh --serial-adapter` adds (D195). Leave it
out if the installer cannot set up the port.

`chip` is the label of the chip as `gpiodetect` prints it in brackets, or `gpiochipN`.
Use the label if possible, because it does not change between kernels.
`line` is the offset on that chip.
Choose pins that are free at boot (no boot straps, no default function). A test
checks that the values are valid and that no line is suggested twice.

## Rules

- Manifests are data. No shell, no paths outside this tree. A test limits the values
  that go into a command line (module names, overlays) to letters, digits and
  `_-*,=`. An extlinux overlay is a `.dtbo` path, so it can also have
  `/`, `.` and `+`.
- `tapkvm-server board boot-config --apply` writes the boot settings
  (`[install] boot_config`, `overlays`, `gpu_mem`) for all three methods
  (`rpi-config-txt`, `armbian-env`, `extlinux`). The command is idempotent and keeps every
  other line. Run it without `--apply` to see what it would change.
- `[install] usb_section` is the model filter of `config.txt` (`pi0`, `pi4`) for
  the overlay of the USB port. Another model ignores the overlay then (D193).
- `sudo tapkvm-server board set vendor/board` saves the board in config.toml
  (`[board] id`), so the installer and every service use the same profile.
  `board show` tells if the profile came from TAPKVM_BOARD, config.toml or detection.
- `deny_unknown_fields`: a typo in a key makes the tests of the build fail. TapKVM does not ignore it.
- The code *probes first* (capture device, encoder, the driver of the Wi-Fi
  interface). The profile tells what to expect and what TapKVM cannot probe.
