# shellcheck shell=bash
# Containers of another processor (docker run --platform linux/arm64 or
# linux/arm/v7, D153): the kernel hands their programs to qemu through
# binfmt_misc, which needs an entry per processor, enabled, with the F flag
# (the interpreter is opened when the entry is made, so it also works inside
# a container). scripts/bootstrap.sh installs it; CI sets it up with
# docker/setup-qemu-action. Sourced by scripts/test-client-floor.sh and
# scripts/package.sh; scripts/lib/test-qemu.sh tests it with fake entries.
#   TAPKVM_BINFMT_DIR: the binfmt_misc folder (default /proc/sys/fs/binfmt_misc)

# qemu_name PLATFORM: the qemu (and binfmt entry) name of a Docker platform.
qemu_name() {
  case "${1#linux/}" in
    arm64|aarch64) echo aarch64 ;;
    arm/v7|arm/v6|arm|armv7l|armv6l|armhf) echo arm ;;
    amd64|x86_64) echo x86_64 ;;
    *) echo "${1#linux/}" ;;
  esac
}

# qemu_check PLATFORM…: each foreign platform can run here; else says why and how, returns 1.
qemu_check() {
  local p q f dir=${TAPKVM_BINFMT_DIR:-/proc/sys/fs/binfmt_misc} here bad=0 why
  here=$(qemu_name "$(uname -m)")
  for p in "$@"; do
    q=$(qemu_name "$p"); [ "$q" = "$here" ] && continue
    f="$dir/qemu-$q"; why=""
    if [ ! -f "$f" ]; then why="is not set up (no $f)"
    elif [ "$(sed -n 1p "$f")" != enabled ]; then why="is disabled ($f)"
    elif ! sed -n 's/^flags: *//p' "$f" | grep -q F; then why="is set up without the F flag, so it works on this machine but not in a container ($f)"
    fi
    [ -z "$why" ] && continue
    echo "error: running $p programs (qemu-$q) $why" >&2
    bad=1
  done
  if [ "$bad" = 1 ]; then
    echo "  fix: scripts/bootstrap.sh installs it (apt: qemu-user-binfmt; dnf: qemu-user-static; pacman: qemu-user-static qemu-user-static-binfmt); CI: docker/setup-qemu-action" >&2
    return 1
  fi
}
