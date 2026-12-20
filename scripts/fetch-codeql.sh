#!/usr/bin/env bash
# The CodeQL CLI that CI's code scanning uses (.github/workflows/codeql.yml), for
# the local gate: the bundle that the pinned codeql-action ships, checked against
# its pinned SHA-256.
#
#   scripts/fetch-codeql.sh          # download once into $TAPKVM_TOOLS; print the codeql path
#
# scripts/check.sh --codeql runs it (scripts/lib/codeql-local.sh), so a code
# scanning alert fails here before a push. Linux x64 only; about 530 MB.
set -euo pipefail
cd "$(dirname "$0")/.."
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
# Keep in step with codeql.yml: CODEQL_ACTION is the commit its init and analyze
# steps pin, and that action's src/defaults.json names this bundle
# (scripts/lib/test-ci.sh checks the commit).
# shellcheck disable=SC2034  # read by scripts/lib/test-ci.sh
CODEQL_ACTION="536ab0cf61cdc964bbc218ac93b5274e7c297b2c"
CODEQL_VERSION="2.27.7"
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) ASSET=linux64; SHA=929faa2683c903257ba137f4433611ba7780993fa323286173211949cf6cf29e ;;
  *) echo "codeql: no pinned download for $(uname -s)-$(uname -m); code scanning runs on GitHub" >&2; exit 1 ;;
esac
DIR="$TAPKVM_TOOLS/codeql-$CODEQL_VERSION"
if [ ! -x "$DIR/codeql/codeql" ]; then
  command -v zstd >/dev/null || { echo "codeql: zstd is needed to unpack the bundle (apt install zstd)" >&2; exit 1; }
  mkdir -p "$TAPKVM_TOOLS"
  T=$(mktemp -d "$TAPKVM_TOOLS/.codeql-XXXXXX"); trap 'rm -rf "$T"' EXIT
  f="codeql-bundle-$ASSET.tar.zst"
  echo "downloading the CodeQL bundle $CODEQL_VERSION ($ASSET, about 530 MB)..." >&2
  curl -fsSL --proto '=https' -o "$T/$f" "https://github.com/github/codeql-action/releases/download/codeql-bundle-v$CODEQL_VERSION/$f"
  echo "$SHA  $T/$f" | sha256sum -c - >/dev/null || { echo "codeql: checksum mismatch, not installed" >&2; exit 1; }
  mkdir "$T/out"
  zstd -dc "$T/$f" | tar -x -C "$T/out"
  rm -rf "$DIR"; mv "$T/out" "$DIR"
fi
echo "$DIR/codeql/codeql"
