#!/usr/bin/env bash
# Runs the installer's first two steps (checks + packages) in clean containers
# of each supported distribution, to prove that the OS profile is detected,
# every package name in distros/<os>/packages resolves (or is skipped on
# purpose) and the essentials end up installed. Then checks that an operating
# system marked "not supported" is refused with its reason instead of being
# half-installed. Needs Docker and an x86-64 server build (scripts/build-all.sh).
# Usage: scripts/test-installer.sh [image…]
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$REPO/dist/prod/bin/linux-x86_64/tapkvm-server"   # scripts/lib/dist.sh
[ -x "$BIN" ] || { echo "build first: scripts/build-all.sh (needs $BIN)" >&2; exit 1; }
MOUNTS=(-v "$REPO/scripts:/tapkvm/scripts:ro" -v "$REPO/distros:/tapkvm/distros:ro" -v "$BIN:/tapkvm/tapkvm-server:ro")
IMAGES=("$@")
# The supported distributions: one list (D142).
[ ${#IMAGES[@]} -gt 0 ] || mapfile -t IMAGES < <(grep -vE '^\s*(#|$)' "$REPO/scripts/lib/distro-images.txt" | awk '{print $1}')
fail=0
# Downloaded packages kept between runs (scripts/lib/pkg-cache.sh). TAPKVM_DOCKER_LIMITS:
# --cpus/--memory from scripts/test-distros.sh when it runs images side by side.
# shellcheck source=scripts/lib/pkg-cache.sh
source "$REPO/scripts/lib/pkg-cache.sh"
read -r -a LIMITS <<< "${TAPKVM_DOCKER_LIMITS:-}"
for img in "${IMAGES[@]}"; do
  echo "=== $img"
  pkgcache_args "$img"
  if docker run --rm --name "tapkvm-installer-$(echo "$img" | tr '/:.' '---')-$$" ${LIMITS[@]+"${LIMITS[@]}"} "${PKGCACHE_ARGS[@]+"${PKGCACHE_ARGS[@]}"}" \
      "${MOUNTS[@]}" -e PKGCACHE_PRELUDE="$PKGCACHE_PRELUDE" -e TAPKVM_SETUP_STOP_AFTER_PACKAGES=1 "$img" \
      bash -c 'eval "$PKGCACHE_PRELUDE"; set -o pipefail; /tapkvm/scripts/setup.sh --yes --binary /tapkvm/tapkvm-server 2>&1 | grep -E "==>|board:|OS profile|clock:|installer tools|installing tools|CA cert|package sources|package manager|skipped|packages OK|error|warning" && useradd -m -s /bin/sh tapkvmtest && /tapkvm/scripts/preflight/shells.sh --fix 2>&1 | grep -E "shell:|bash:|zsh:|Oh My Zsh|plugin|login shell|warning" && [ "$(getent passwd tapkvmtest | cut -d: -f7)" = "$(command -v zsh)" ] && [ "$(getent passwd root | cut -d: -f7)" = "$(command -v zsh)" ] && runuser -u tapkvmtest -- zsh -ic "echo \"    zsh as tapkvmtest: Oh My Zsh \$ZSH, plugins \$#plugins, suggestions \${+functions[_zsh_autosuggest_start]}\"" 2>&1 | grep "Oh My Zsh /usr/share/oh-my-zsh, plugins 9, suggestions 1" && /tapkvm/tapkvm-server os runtime | sed "s/^/    runtime: /" | tee /dev/stderr | grep -q "gnu_tar=yes" && { ! grep -qiE "^ID(_LIKE)?=.*(fedora|rhel|suse)" /etc/os-release || { command -v restorecon >/dev/null && echo "    restorecon: installed (SELinux labels, D136)"; }; }'; then
    echo "--- $img: OK"
  else
    echo "--- $img: FAILED"; fail=1
  fi
done
# Refusal: must stop in step 1, say why, and install nothing.
if [ $# -eq 0 ]; then
  img=alpine:3.21   # no profile support (OpenRC, apk): must be refused
  echo "=== $img (must be refused)"
  out=$(docker run --rm "${MOUNTS[@]}" "$img" sh -c 'apk add -q bash >/dev/null 2>&1; bash /tapkvm/scripts/setup.sh --yes --binary /tapkvm/tapkvm-server 2>&1; echo "exit=$?"') || true
  echo "$out" | grep -E "OS profile|error|exit=" || true
  if echo "$out" | grep -q "is not supported yet" && echo "$out" | grep -q "exit=1" && ! echo "$out" | grep -q "2/8"; then
    echo "--- $img: refused as expected"
  else
    echo "--- $img: NOT refused cleanly"; fail=1
  fi
fi
exit $fail
