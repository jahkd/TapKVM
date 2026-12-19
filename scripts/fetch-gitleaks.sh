#!/usr/bin/env bash
# The secret scanner CI runs (gitleaks, .github/workflows/codeql.yml, job secrets),
# for the local gate: the same version, checked against the same pinned SHA-256.
#
#   scripts/fetch-gitleaks.sh          # download once into $TAPKVM_TOOLS; print its path
#
# scripts/check.sh runs it from there (or gitleaks on the PATH) before every commit,
# so a finding fails here, not first on GitHub. Linux x64 and arm64, macOS arm64.
set -euo pipefail
cd "$(dirname "$0")/.."
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
# Keep in step with codeql.yml (scripts/lib/test-ci.sh checks it).
GITLEAKS_VERSION="8.30.1"
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)  ASSET=linux_x64;   SHA=551f6fc83ea457d62a0d98237cbad105af8d557003051f41f3e7ca7b3f2470eb ;;
  *) echo "gitleaks: no pinned download for $(uname -s)-$(uname -m); install gitleaks $GITLEAKS_VERSION on the PATH" >&2; exit 1 ;;
esac
BIN="$TAPKVM_TOOLS/gitleaks-$GITLEAKS_VERSION"
if [ ! -x "$BIN" ]; then
  mkdir -p "$TAPKVM_TOOLS"
  T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
  f="gitleaks_${GITLEAKS_VERSION}_${ASSET}.tar.gz"
  echo "downloading gitleaks $GITLEAKS_VERSION ($ASSET)..." >&2
  curl -fsSL --proto '=https' -o "$T/$f" "https://github.com/gitleaks/gitleaks/releases/download/v${GITLEAKS_VERSION}/$f"
  echo "$SHA  $T/$f" | sha256sum -c - >/dev/null || { echo "gitleaks: checksum mismatch, not installed" >&2; exit 1; }
  tar -xzf "$T/$f" -C "$T" gitleaks
  install -m 755 "$T/gitleaks" "$BIN"
fi
echo "$BIN"
