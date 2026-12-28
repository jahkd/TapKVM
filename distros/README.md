# Systems that the box runs on

One directory for each operating system: `distros/<id>/`. A device is a **board**
([`boards/`](../boards/README.md)) plus an **operating system**. Each has its own
description, so that any pair works (D69).

| OS | Support |
|---|---|
| Raspberry Pi OS | yes. The recommended system for a Raspberry Pi |
| Debian 13 and 12, Ubuntu 26.04 and 24.04, Fedora 44 | yes |
| Arch Linux (also Arch Linux ARM, Manjaro) | yes |
| Rocky Linux 9, AlmaLinux 9 and 10 (also RHEL, CentOS Stream, Oracle Linux) | yes, with the profile `el`: dnf, with EPEL and CRB turned on |
| Armbian | yes, with the package names of Debian and its own zram |
| DietPi, Alpine, openSUSE | no: the installer stops and gives the reason |
| FreeBSD and other BSDs | no: capture (V4L2), the USB gadget, systemd, NetworkManager and nftables are parts of Linux |

`scripts/test-distros.sh` runs in nine container images of six distributions, for each
release. It does the unit tests, the package install and the full installer with
systemd. It also does the upgrade from the last release, on all of them except Arch Linux.
On Arch Linux, the package is the update package, which the test unpacks as a device does.
[docs/PLATFORMS.md](../docs/PLATFORMS.md#linux-distributions-for-the-box)
has the table for each system.

Related systems match through `ID_LIKE`: Linux Mint is Ubuntu, EuroLinux is Enterprise
Linux, Nobara is Fedora and EndeavourOS is Arch. If no profile matches, the installer
names the system and installs nothing.

## What TapKVM needs from a system

- **systemd** (services, hardening, timers).
- **NetworkManager** (Wi-Fi setup, the setup hotspot, self-repair).
- **GStreamer 1.x** with the base, good, bad and ugly plugins, `v4l-utils` and ALSA.
- A package manager that the installer knows: **apt, dnf (or yum) or pacman**. The
  installer never trusts the key of a repository by itself.

## Files of a profile

```
distros/<id>/
  os.toml              what the OS is and uses (read by the server and the installer)
  packages             package names, one per line (`name @condition`)
  fixtures/os-release  a real /etc/os-release, used by the tests
  fixtures/files       marker files present on that OS (one path per line), if it has any
```

`distros/debian/os.toml` explains each field. These commands show the profiles:

```bash
tapkvm-server os list      # every profile
tapkvm-server os show      # the profile that this system matches
tapkvm-server os env       # the values that the installer uses
```

## Add an operating system

1. Run `cp -r distros/debian distros/<id>` and edit `os.toml`. Copy `ids` and
   `id_like` from `/etc/os-release` of the system. If the OS reports the `ID` of
   another system, use `files` (Raspberry Pi OS 64-bit says `debian`).
2. Copy the real `/etc/os-release` to `fixtures/os-release`.
3. Write `packages` with the names of that OS. To use another list, delete the file and
   set for example `packages = "debian"` in `os.toml`.
4. Run `cargo test -p tapkvm-server distro::`. It checks the manifests, the package files,
   and that each fixture finds its own directory.
5. If the OS has a container image, add it to `scripts/lib/distro-images.txt`. Then run
   `scripts/test-distros.sh <image>` and set `status = "packages-tested"`. Set `tested`
   only after a full install on a device.

**A new package manager** (for example apk) needs more: `scripts/install/20-packages.sh`,
`scripts/preflight/` (`common.sh`, `sources.sh`, `tools.sh`, `shells.sh`), and `modules.rs`,
`netd_compliance.rs` and `netd/handle.rs` of the server. The support for pacman shows each place.
`extra_repos` (only `epel` today) names repositories that the installer turns on first.
Another init system needs its own service files in `deploy/`.

Until all parts exist, keep `supported = false` and write the reason in `missing`.
People who work on the port can run the installer with `--force-os`.
