# Boards

One directory for each board: `boards/<vendor>/<board>/`. All that TapKVM knows about
a board is here, not in different parts of the code (D69). A device is a **board** plus
an **operating system**. The system part is in [`distros/`](../distros/README.md).
[docs/BOARDS.md](../docs/BOARDS.md) lists all boards.

```
boards/<vendor>/<board>/
  board.toml     what the board is and needs (read by the server and the installer)
  QUIRKS.md      lessons from the real board (optional)
  fixtures/      files copied from a real board, used by the tests
    model        /proc/device-tree/model
```

```bash
tapkvm-server board list      # every profile
tapkvm-server board show      # the profile of this machine, and where the choice came from
tapkvm-server board env       # the values that the installer uses
```

## Does a board need a profile?

Often not. A board without a profile gets `generic/linux`: a USB HDMI capture card (or the V4L2 device
that you set) and the encoder that GStreamer finds. It makes no changes to the boot
settings. Remote keyboard and mouse work if the kernel shows a USB device controller,
or with an adapter.

A profile has the data that TapKVM cannot probe. Examples are device-tree overlays, the
USB port that can act as a device, and the modules to load again when capture or Wi-Fi stops.

## Add a board

1. Run `cp -r boards/TEMPLATE boards/<vendor>/<board>` and edit `board.toml`. The file
   explains each field. Leave out what you do not know: the defaults are safe
   ("not supported", "none").
2. On the board, run `tr -d '\0' < /proc/device-tree/model > model` and copy the file to
   `fixtures/`. A PC has no such file: it matches by DMI.
3. Make `[match] model` specific, so that your fixture finds *your* directory. The longest
   text that matches wins.
4. Run `cargo test -p tapkvm-server board::`. It checks each manifest and fixture.
5. Run `TAPKVM_REGEN_GOLDEN=1 cargo test -p tapkvm-server golden` and read the difference.
   It updates `docs/BOARDS.md` and the list of protected modules.
6. Keep `status = "from-docs"`, and put `FROM-DOCS` in the comment of each value that
   comes from a document.

**A new capture driver:** each module in `[capture] modules` must map to the `backend` of the
profile. The test `every_board_profile_maps_to_a_pipeline` checks it. Add the driver to
`DRIVERS` in `crates/tapkvm-server/src/pipeline/backend.rs`, with the name that
`v4l2-ctl --info` shows on the board (D156). The bridge `tc358743` is an exception and does
not go in `DRIVERS`. The backend must also have a pipeline in
`crates/tapkvm-server/src/tests/golden/video-pipelines.txt`. For a new capture path or encoder, see
[docs/HARDWARE.md](../docs/HARDWARE.md#add-a-board-or-an-operating-system).

**Protected modules:** TapKVM keeps the modules of *all* profiles loaded on every board. Thus
a wrong detection cannot remove this protection.

## Board verification (from `from-docs` to `tested`, D136)

The dashboard shows how many values of a profile come from the documentation. A test
refuses a profile marked `tested` that still has a `FROM-DOCS` value. To verify a profile:

1. Install TapKVM on the board ([docs/SETUP.md](../docs/SETUP.md)).
2. Run these commands on the board:
   - `tapkvm-server board show` must print **this** profile, not `generic/…`.
   - `tapkvm-server os runtime` must list no problem.
   - `tapkvm-server hardware` shows the TPM, the clock and the crypto instructions.
3. Copy the real `model` into `fixtures/`. Also copy the outputs that the profile uses:
   `lsmod`, `aplay -l`, `v4l2-ctl --list-devices`, and `gpioinfo` for `[gpio]`.
4. On the board, run `sudo /usr/share/tapkvm/scripts/pi-check.sh` (capture, encoder, sound,
   temperature, power). In a source copy, it is `sudo scripts/pi-check.sh`. From the PC, run `scripts/pi-smoke.sh <user>@<board>` (a viewer gets and decodes
   video). Both must pass. Write down the frame rate and the bitrate.
5. Check each `FROM-DOCS` value, correct it and remove the mark:
   - a GPIO line with a meter or an LED
   - the UART with a serial adapter
   - `max_fps_1080` with step 4 at 1080p.

   A value that you cannot check keeps its mark, and the profile stays `from-docs`.
6. Set `status = "tested"` and add what you learned to `QUIRKS.md`. Update the row of the board in
   `docs/HARDWARE.md` and the table of real devices in `docs/TESTING.md` §4. Then run
   `cargo test -p tapkvm-server board::`.

## Fields that need more explanation

### Limits (`[video]`)

| Key | Meaning |
|---|---|
| `max_fps_1080` | Highest frame rate at 1080p that the board can do (0 = the limit of the encoder). It can only make the limit of the encoder lower (D134) |
| `max_fps` | Highest frame rate at any size (0 or absent = the limit of the encoder) |
| `max_bitrate_kbps` | Recommended top bitrate (D133). The quality levels scale down to it. 0 or absent = no limit. Set it for boards that are slow to encrypt and send the stream (Zero 2 W 4000, Pi 3 5000) |
| `second_stream` | `true`: the encoder has room for the main stream and the light stream together. Only with a source for the chip. Absent = `false` |

### Suggested pins (`[gpio]`, `[serial]`, D134)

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

- `chip` is the label that `gpiodetect` prints in brackets, or `gpiochipN`. Use the label
  if possible, because it does not change between kernels. `line` is the offset on that chip.
- Select pins that are free at boot (no boot straps, no default function). A test checks
  that the values are valid and that no line is suggested twice.
- `serial.level` is the voltage of the pins if it is not 3.3 V: `level = "1.8 V"`. The page
  then tells the person to put a logic level converter in each signal wire.
- `serial.boot` has the boot settings that `setup-pi.sh --serial-adapter` adds (D195). Leave
  it out if the installer cannot set up the port.

### Boot settings (`[install]`)

- `tapkvm-server board boot-config` shows what it would change. With `--apply`, it writes
  `overlays` and `gpu_mem` for the method in `boot_config` (`rpi-config-txt`, `armbian-env`
  or `extlinux`). It keeps every other line, and you can run it again.
- `usb_section` is the model filter of `config.txt` (`pi0`, `pi4`) for the overlay of the USB
  port. Another model then ignores the overlay (D193).

## Rules

- A manifest is data: no shell, and no paths outside this tree. Values that go into a command
  line (module names, overlays) can have only letters, digits and `_-*,=`. An extlinux
  overlay is a `.dtbo` path, so it can also have `/`, `.` and `+`.
- A key that does not exist makes the tests fail (`deny_unknown_fields`).
- The code *probes first* (capture device, encoder, Wi-Fi driver). The profile tells what to
  expect, and what TapKVM cannot probe.
- `sudo tapkvm-server board set <vendor>/<board>` saves the board in `config.toml` (`[board] id`).
  The installer and every service then use that profile.
