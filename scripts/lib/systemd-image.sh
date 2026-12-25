# shellcheck shell=bash
# Containers with systemd as PID 1, for the scripts that test real units:
# test-systemd-install.sh and test-client-update-unit.sh. Source pkg-cache.sh first.

# systemd_image IMAGE: IMAGE with systemd added where the image leaves it out,
# made once (and again when this recipe changes) and kept.
systemd_image() {
  local img=$1 add tag name
  case "$(pkgcache_family "$img")" in
    apt) add='apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq systemd systemd-sysv dbus >/dev/null' ;;
    dnf) add='dnf -y -q install systemd >/dev/null' ;;
    pacman) add='true' ;;   # systemd is part of the base image
    *) echo "error: $img: no package manager known for it in $LIST" >&2; return 1 ;;
  esac
  # Units that change the kernel for everyone, not the container: never run
  # here. systemd-binfmt unregisters every binfmt handler when it stops (it
  # wiped this machine's qemu handlers, D156); systemd-sysctl writes kernel
  # settings. The container is unprivileged too, so /proc/sys is read-only.
  add="$add && systemctl mask systemd-binfmt.service proc-sys-fs-binfmt_misc.automount proc-sys-fs-binfmt_misc.mount systemd-sysctl.service >/dev/null 2>&1"
  # x86-64, asked for by name: Docker keeps one CPU type per tag, and another
  # test may have pulled the same name for ARM.
  tag="tapkvm-systemd-$(echo "$img" | tr '/:.' '---'):$(printf '%s amd64' "$add" | sha256sum | cut -c1-12)"
  if ! docker image inspect "$tag" >/dev/null 2>&1; then
    name="tapkvm-systemd-prep-$(echo "$img" | tr '/:.' '---')-$$"
    docker rm -f "$name" >/dev/null 2>&1 || true
    docker run --name "$name" --platform linux/amd64 "$img" bash -c "$add" >&2 || { docker rm -f "$name" >/dev/null 2>&1; return 1; }
    docker commit --change 'CMD ["/usr/lib/systemd/systemd"]' --change 'STOPSIGNAL SIGRTMIN+3' "$name" "$tag" >/dev/null
    docker rm -f "$name" >/dev/null
  fi
  echo "$tag"
}
