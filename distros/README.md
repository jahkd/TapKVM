# Operating systems

One directory per operating system: `distros/<id>/`. A device is a **board**
([`boards/`](../boards/README.md)) plus an **operating system**; they are
described separately so that any pair works (DECISIONS.md D69).

```
distros/<id>/
  os.toml              what the OS is and uses (read by the server and the installer)
  packages             package names, one per line (`name @condition`)
  fixtures/os-release  a real /etc/os-release, used by the tests
  fixtures/files       marker files present on that OS (one path per line), if it has any
```

`tapkvm-server os list` prints every profile, `tapkvm-server os show` the one this
system matches, `tapkvm-server os env` the values the installer uses.

| OS | State |
|---|---|
| Raspberry Pi OS | tested on a device |
| Debian 13, Ubuntu 26.04 and 24.04, Fedora 41, Arch (and Arch Linux ARM, Manjaro) | package step tested in containers (`scripts/test-installer.sh`) |
| Armbian | untested (Debian package names, its own zram) |
| DietPi, openSUSE, Alpine | **not supported yet**: the installer stops and says what is missing |

Derivatives are matched through `ID_LIKE` (Linux Mint → Ubuntu, Rocky → Fedora,
EndeavourOS → Arch). An OS with no match is refused by name; nothing is installed.

## What TapKVM needs from an OS

- **systemd** (services, hardening, timers).
- **NetworkManager** (Wi-Fi setup, the setup hotspot, self-repair).
- **GStreamer 1.x** with the base/good/bad/ugly plugin sets, `v4l-utils`, ALSA.
- A package manager the installer drives: **apt, dnf or pacman** today.

## Adding an operating system

1. `cp -r distros/debian distros/<id>` and edit `os.toml`. Take `ids` and
   `id_like` from the system's `/etc/os-release`; use `files` when the OS
   reports another system's `ID` (Raspberry Pi OS 64-bit says `debian`).
2. Copy the real `/etc/os-release` to `fixtures/os-release`.
3. Write `packages` in that OS's names, or set `packages = "debian"` in
   `os.toml` to reuse another list.
4. `cargo test -p tapkvm-server distro::` checks manifests, package-file syntax and
   that every fixture detects its own directory.
5. If it has a container image: add it to `scripts/test-installer.sh` and run it.
   Set `status = "packages-tested"`; `tested` only after a full install on a device.
6. A package manager the installer doesn't drive yet (zypper, apk) is a change
   in `scripts/install/20-packages.sh`: three places (`available`, refresh,
   install). An init system other than systemd needs its own service files in
   `deploy/`; until then keep `supported = false` and say so in `missing`.

`supported = false` is not a dead end: `--force-os` runs the installer anyway,
for people working on the port.
