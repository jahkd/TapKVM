#!/usr/bin/env bash
# Test of scripts/lib/qemu.sh (D153): before a container of another processor
# runs (--platform linux/arm64, linux/arm/v7), the kernel must hand its
# programs to qemu, in containers too (binfmt_misc with the F flag). Fake
# binfmt_misc folders stand in for the kernel's. Cases:
#  a) the platform names map to the qemu names (arm64 → aarch64, arm/v7 → arm),
#     and this machine's own processor needs nothing
#  b) an entry that is enabled with the F flag passes
#  c) a missing entry, a disabled one, and one without F (works on the host,
#     not in a container) each fail and say how to fix it on this system
#  d) scripts/bootstrap.sh installs qemu for each package family, and the
#     scripts that start foreign containers check first
set -euo pipefail
cd "$(dirname "$0")/../.."
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }
[ -f scripts/lib/qemu.sh ] || fail "no scripts/lib/qemu.sh"
# shellcheck source=scripts/lib/qemu.sh
source scripts/lib/qemu.sh
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT

# a) names
[ "$(qemu_name linux/arm64)" = aarch64 ] && [ "$(qemu_name linux/arm/v7)" = arm ] && [ "$(qemu_name linux/riscv64)" = riscv64 ] \
  || fail "a) qemu names: $(qemu_name linux/arm64) $(qemu_name linux/arm/v7) $(qemu_name linux/riscv64)"
here=$(qemu_name "linux/$(uname -m)")
TAPKVM_BINFMT_DIR="$T/none" qemu_check "linux/$(uname -m)" >/dev/null 2>&1 || fail "a) this machine's own processor ($here) needed qemu"; ok

# b) enabled, with F
mkdir -p "$T/good"; printf 'enabled\ninterpreter /usr/bin/qemu-aarch64\nflags: POCF\n' > "$T/good/qemu-aarch64"
printf 'enabled\ninterpreter /usr/libexec/qemu-binfmt/arm-binfmt-P\nflags: PF\n' > "$T/good/qemu-arm"
out=$(TAPKVM_BINFMT_DIR="$T/good" qemu_check linux/arm64 linux/arm/v7 2>&1) || fail "b) enabled with F failed: $out"; ok

# c) missing, disabled, no F
mkdir -p "$T/bad"; printf 'disabled\ninterpreter /usr/bin/qemu-aarch64\nflags: F\n' > "$T/bad/qemu-aarch64"
printf 'enabled\ninterpreter /usr/bin/qemu-arm\nflags: P\n' > "$T/bad/qemu-arm"
for c in "linux/riscv64:not set up" "linux/arm64:disabled" "linux/arm/v7:without the F flag"; do
  out=$(TAPKVM_BINFMT_DIR="$T/bad" qemu_check "${c%%:*}" 2>&1) && fail "c) ${c%%:*} passed"
  grep -q "${c#*:}" <<<"$out" || fail "c) ${c%%:*}: expected '${c#*:}' in: $out"
  grep -q "scripts/bootstrap.sh" <<<"$out" || fail "c) ${c%%:*}: the fix is not named: $out"
done; ok

# d) who installs and who checks
grep -q 'qemu-user-binfmt' scripts/bootstrap.sh || fail "d) bootstrap.sh does not install qemu on apt systems"
grep -q 'qemu-user-static' scripts/bootstrap.sh || fail "d) bootstrap.sh does not install qemu on dnf or pacman systems"
for s in scripts/test-client-floor.sh scripts/package.sh; do
  grep -q 'qemu_check' "$s" || fail "d) $s starts foreign containers without qemu_check"
done
grep -q 'docker/setup-qemu-action@[0-9a-f]\{40\}' .github/workflows/ci.yml || fail "d) CI does not set up qemu (docker/setup-qemu-action, pinned)"; ok
echo "qemu: $n checks passed"
