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
| Debian 13 and 12, Ubuntu 26.04 and 24.04, Fedora 44, Arch (and Arch Linux ARM, Manjaro) | tested in containers (`scripts/test-distros.sh`: unit tests, our packages, the upgrade from the previous release, the installer's package step) |
| Enterprise Linux: Rocky Linux 9, AlmaLinux 9 and 10 (also RHEL, CentOS Stream, Oracle Linux) | profile `el`, dnf (yum on version 7) with EPEL and CRB enabled from the distribution's own repositories; tested in containers like the row above (the profile still says `untested`: never installed on a device) |
| openSUSE Leap 15.6 and Tumbleweed | zypper; tested in containers like the rows above (profile `untested`, as for Enterprise Linux) |
| openSUSE MicroOS | **not supported**: read-only root, packages applied only at the next boot; the installer stops and says to use Tumbleweed or Leap |
| Armbian | untested (Debian package names, its own zram) |
| DietPi, Alpine | **not supported yet**: the installer stops and says what is missing |
| FreeBSD and other BSDs | not possible for the device: capture (V4L2), the USB keyboard/mouse/drive gadget, systemd, NetworkManager and nftables are Linux-only. The viewer app could be built there later |

Package managers the installer drives: apt, dnf (or yum where only that exists), zypper, pacman. Repository keys are never trusted automatically.

Derivatives are matched through `ID_LIKE` (Linux Mint → Ubuntu, EuroLinux → Enterprise Linux, Nobara → Fedora,
EndeavourOS → Arch). An OS with no match is refused by name; nothing is installed.

## What TapKVM needs from an OS

- **systemd** (services, hardening, timers).
- **NetworkManager** (Wi-Fi setup, the setup hotspot, self-repair).
- **GStreamer 1.x** with the base/good/bad/ugly plugin sets, `v4l-utils`, ALSA.
- A package manager the installer drives: **apt, dnf (yum on old Enterprise Linux), zypper or pacman** (not apk yet).

## Adding an operating system

1. `cp -r distros/debian distros/<id>` and edit `os.toml`. Take `ids` and
   `id_like` from the system's `/etc/os-release`; use `files` when the OS
   reports another system's `ID` (Raspberry Pi OS 64-bit says `debian`).
2. Copy the real `/etc/os-release` to `fixtures/os-release`.
3. Write `packages` in that OS's names, or set `packages = "debian"` in
   `os.toml` to reuse another list.
4. `cargo test -p tapkvm-server distro::` checks manifests, package-file syntax and
   that every fixture detects its own directory.
5. If it has a container image: add it to `scripts/lib/distro-images.txt` (the one list for
   `scripts/test-installer.sh`, `scripts/test-distros.sh` and CI) and run `scripts/test-distros.sh <image>`.
   Set `status = "packages-tested"`; `tested` only after a full install on a device.
6. A package manager the installer doesn't drive yet (apk) is a change in
   `scripts/install/20-packages.sh` (`available`, install), `scripts/preflight/`
   (`common.sh`, `sources.sh` refresh, `tools.sh` column, `shells.sh`) and the
   server (`modules.rs`, `netd_compliance.rs`); zypper's support shows each place.
   `extra_repos` (only `epel` today) names repositories the installer enables first. An init system other than systemd needs its own service files in
   `deploy/`; until then keep `supported = false` and say so in `missing`.

`supported = false` is not a dead end: `--force-os` runs the installer anyway,
for people working on the port.
