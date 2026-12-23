#!/usr/bin/env bash
# shellcheck disable=SC2016  # the container script is single-quoted on purpose
# The real installer on each supported distribution with systemd running as
# PID 1 (D156), in a container, as on a freshly installed machine: setup.sh
# --yes with this build's server, then
#   - tapkvm-server and tapkvm-netd are enabled and active (the unit's user,
#     groups and sandbox work on this distribution's systemd);
#   - the admin page answers on its port, and /api/info reports the
#     certificate that `tapkvm-server fingerprint` prints;
#   - where firewalld runs (Fedora, Enterprise Linux), the port is open;
#   - a second run (an update, --skip-packages) keeps both services active;
#   - the box's own update path (D89, audit A9: the only one on Arch): this
#     build as a signed .tapkvmpkg, signed with a throwaway key trusted only in
#     the container, applied with `tapkvm-server admin update apply` (so
#     scripts/update-apply.sh runs as a systemd job), then rolled back: each
#     ends "done" / "rolled-back" with both services active and a user made
#     before the update still there.
# The unit and package steps of scripts/test-distros.sh run without systemd;
# only this one starts the services the way a user's machine does. Wi-Fi,
# capture and the USB gadget stay with real hardware (scripts/pi-smoke.sh).
#
#   scripts/test-systemd-install.sh [image…]   (default: scripts/lib/distro-images.txt)
# Env: TAPKVM_SYSTEMD_BINARY  the x86-64 server to install
#                             (default dist/prod/bin/linux-x86_64/tapkvm-server)
#      TAPKVM_DOCKER_LIMITS   --cpus/--memory from scripts/test-distros.sh
# Needs Docker. Unprivileged: systemd gets its own writable cgroup subtree and
# SYS_ADMIN inside it; /proc/sys stays read-only, and the image masks the
# units that would change this machine (binfmt handlers, kernel settings).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
# shellcheck source=scripts/lib/pkg-cache.sh
source scripts/lib/pkg-cache.sh
LIST=scripts/lib/distro-images.txt
BIN=${TAPKVM_SYSTEMD_BINARY:-dist/prod/bin/linux-x86_64/tapkvm-server}
[ -x "$BIN" ] || { echo "error: $BIN missing (scripts/build-all.sh linux-x86_64)" >&2; exit 2; }
IMAGES=("$@")
[ ${#IMAGES[@]} -gt 0 ] || mapfile -t IMAGES < <(grep -vE '^\s*(#|$)' "$LIST" | awk '{print $1}')
read -r -a LIMITS <<<"${TAPKVM_DOCKER_LIMITS:-}"

# The update package: this build, signed with a key made for this run only.
# Its public half goes to a temporary folder (cargo xtask release-key
# --pub-dir), never to deploy/update-keys, which every device trusts.
UPD=$(mktemp -d "${TMPDIR:-/tmp}/tapkvm-systemd-update.XXXXXX")
trap 'python3 -c "import shutil,sys; shutil.rmtree(sys.argv[1], ignore_errors=True)" "$UPD"' EXIT
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh >/dev/null
cargo xtask release-key --key "$UPD/test.pk8" --pub-dir "$UPD/pub" >/dev/null
cargo xtask bundle --target x86_64-unknown-linux-musl --binary "$BIN" --version "$(scripts/lib/version.sh server)" --key "$UPD/test.pk8" --keys "$UPD/pub" -o "$UPD/test.tapkvmpkg" >/dev/null
rm -f "$UPD/test.pk8"   # the private half is not needed again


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

one() {
  local img=$1 tag c
  tag=$(systemd_image "$img") || return 1
  c="tapkvm-systemd-$(echo "$img" | tr '/:.' '---')-$$"
  pkgcache_args "$img"
  docker rm -f "$c" >/dev/null 2>&1 || true
  # shellcheck disable=SC2064
  trap "docker rm -f '$c' >/dev/null 2>&1 || true" RETURN
  # Not --privileged: its own cgroup namespace, made writable for systemd (only
  # this container's subtree), and nothing else of the machine's.
  docker run -d --name "$c" --platform linux/amd64 --cgroupns=private -e container=docker --cap-add SYS_ADMIN \
    --security-opt apparmor=unconfined --security-opt seccomp=unconfined --tmpfs /run --tmpfs /run/lock \
    ${LIMITS[@]+"${LIMITS[@]}"} ${PKGCACHE_ARGS[@]+"${PKGCACHE_ARGS[@]}"} \
    -v "$ROOT":/src:ro -v "$ROOT/$BIN":/src-bin/tapkvm-server:ro -v "$UPD":/upd:ro "$tag" \
    sh -c 'mount -o remount,rw /sys/fs/cgroup && exec /usr/lib/systemd/systemd' >/dev/null
  # Refuse to go on if the kernel's settings are writable from inside.
  if docker exec "$c" sh -c 'grep -q " /proc/sys ro," /proc/self/mountinfo'; then :; else
    echo "    the container can write the kernel's settings (/proc/sys): refusing to run the installer"; return 1; fi
  [ "$(docker exec "$c" uname -m)" = x86_64 ] || { echo "    the container is not x86-64 ($(docker exec "$c" uname -m))"; return 1; }
  # running, or degraded (a unit the container can't run, such as a getty)
  # (systemctl answers nothing, "offline" or "starting" until systemd's bus is up: a second or two)
  local st=""
  for _ in $(seq 60); do
    st=$(docker exec "$c" timeout 120 systemctl is-system-running --wait 2>/dev/null || true)
    case "$st" in ""|offline|initializing|starting) sleep 1 ;; *) break ;; esac
  done
  case "$st" in running|degraded) echo "    systemd: $st" ;; *) echo "    systemd did not start ($st)"; return 1 ;; esac
  docker exec -e PKGCACHE_PRELUDE="$PKGCACHE_PRELUDE" "$c" bash -c '
    set -euo pipefail
    eval "$PKGCACHE_PRELUDE"
    fail() { echo "    FAIL: $*"; exit 1; }
    mkdir -p /tapkvm/bin
    for d in scripts deploy distros boards packaging docs; do cp -r "/src/$d" /tapkvm/; done
    cp /src/LICENSE /tapkvm/; cp /src-bin/tapkvm-server /tapkvm/bin/
    run_setup() {   # setup.sh with its step titles and problems shown, the rest in a log
      if ! /tapkvm/scripts/setup.sh --yes --binary /tapkvm/bin/tapkvm-server --no-zsh --no-security-tools "$@" > /tmp/setup.log 2>&1; then
        tail -30 /tmp/setup.log | sed "s/^/      /"; fail "setup.sh $*"
      fi
      grep -E "==> [0-9]|ERROR|Job for" /tmp/setup.log | sed "s/\x1b\[[0-9;]*m//g; s/^/      /" || true
    }
    up() {   # up WHEN: both services enabled and active, within 30 s
      local u t
      for u in tapkvm-netd tapkvm-server; do
        systemctl is-enabled --quiet "$u" || fail "$u is not enabled $1"
        for t in $(seq 30); do systemctl is-active --quiet "$u" && break; sleep 1; done
        systemctl is-active --quiet "$u" || { journalctl -u "$u" --no-pager -n 15 | sed "s/^/      /"; fail "$u is not active $1"; }
      done
      echo "    tapkvm-netd and tapkvm-server active $1"
    }
    run_setup
    up "after the install"
    port=$(sed -n "s/^https_port *= *\([0-9]*\).*/\1/p" /etc/tapkvm/config.toml | head -1); port=${port:-443}
    info=$(curl -sk --max-time 10 "https://127.0.0.1:$port/api/info") || fail "nothing answers on https port $port"
    # The same SHA-256 two ways: AA:BB:… on the command line, aabb… in the API.
    fp=$(TAPKVM_CONFIG=/etc/tapkvm/config.toml tapkvm-server fingerprint 2>/dev/null | tr -d ":" | tr "A-F" "a-f")
    [ ${#fp} = 64 ] || fail "tapkvm-server fingerprint printed no SHA-256"
    case "$info" in *"\"fingerprint\":\"$fp\""*) echo "    admin page on port $port, its certificate as tapkvm-server fingerprint says" ;; *) fail "/api/info: $info (expected fingerprint $fp)" ;; esac
    if systemctl is-active --quiet firewalld 2>/dev/null; then
      firewall-cmd --list-ports | tr " " "\n" | grep -qx "$port/tcp" || fail "firewalld runs and $port/tcp is not open: $(firewall-cmd --list-ports)"
      echo "    firewalld: $port/tcp open"
    fi
    run_setup --skip-packages
    up "after a second run"
    # The update path (D89, A9): apply this build as a package, then roll back.
    tapkvm-server admin user add updtest >/dev/null 2>&1 || fail "admin user add"
    install -m 0644 /upd/pub/*.pub /etc/tapkvm/update-keys/
    wait_update() {   # wait_update WANT: the update job ends with status WANT
      local st=""
      for _ in $(seq 240); do
        # No answer while the services restart: asked again.
        st=$(tapkvm-server admin update status --json 2>/tmp/status.err | sed -n "s/.*\"status\": *\"\([a-z-]*\)\".*/\1/p" | head -1) ||
          { echo "    (no status: $(tail -1 /tmp/status.err))"; st=""; }
        case "$st" in applying|rolling-back|"") sleep 1 ;; *) break ;; esac
      done
      [ "$st" = "$1" ] || { tapkvm-server admin update status 2>&1 | tail -20 | sed "s/^/      /" || true; fail "update ended \"$st\", not \"$1\""; }
    }
    has_user() { tapkvm-server admin user list 2>/dev/null | grep -qw updtest || fail "the user made before the update is gone $1"; }
    tapkvm-server admin update apply /upd/test.tapkvmpkg > /tmp/apply.log 2>&1 || { sed "s/^/      /" /tmp/apply.log; fail "admin update apply"; }
    wait_update done
    up "after the update (update-apply.sh)"
    has_user "after the update"
    tapkvm-server admin update rollback --yes > /tmp/rollback.log 2>&1 || { sed "s/^/      /" /tmp/rollback.log; fail "admin update rollback"; }
    wait_update rolled-back
    up "after going back to the previous release"
    has_user "after going back"
  '
}

fail=0; results=()
for img in "${IMAGES[@]}"; do
  awk -v i="$img" '$1 == i {f=1} END {exit !f}' "$LIST" || { echo "$img is not in $LIST" >&2; exit 2; }
  echo "=== $img: the installer with systemd running"
  if one "$img"; then results+=("ok      $img"); else results+=("FAILED  $img"); fail=1; fi
done
echo "==> installer with systemd:"; printf '    %s\n' "${results[@]}"
exit $fail
