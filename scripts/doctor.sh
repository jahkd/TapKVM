#!/usr/bin/env bash
# Environment report: what this machine has for TapKVM development, with fixes.
#   scripts/doctor.sh          # human-readable; exit 1 if something REQUIRED is missing
#   scripts/doctor.sh --quiet  # only problems
# Writes a copy to $TAPKVM_LOGS/doctor-<host>.log (attach it when asking for help).
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT" || exit 1
QUIET=0; [ "${1:-}" = "--quiet" ] && QUIET=1
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
mkdir -p "$TAPKVM_LOGS"
OUT="$TAPKVM_LOGS/doctor-$(hostname 2>/dev/null || echo host).log"
: > "$OUT"
FAILS=0
line() { printf '%s\n' "$*" | tee -a "$OUT" >/dev/null; [ "$QUIET" = 0 ] && printf '%s\n' "$*"; return 0; }
ok()   { line "  ok    $1  ${2:-}"; }
opt()  { printf '  --    %s  (optional) fix: %s\n' "$1" "$2" | tee -a "$OUT"; }
req()  { FAILS=$((FAILS + 1)); printf '  FAIL  %s  fix: %s\n' "$1" "$2" | tee -a "$OUT"; }
have() { command -v "$1" >/dev/null 2>&1; }

line "TapKVM doctor ($(date -u +%FT%TZ)) $(uname -srm)"
line "repo $ROOT  commit $(git rev-parse --short HEAD 2>/dev/null || echo none)  branch $(git branch --show-current 2>/dev/null || echo -)"
line ""
line "Rust (pinned, in $TAPKVM_CACHE/rust via scripts/rust-env.sh)"
RH="$TAPKVM_CACHE/rust/rustup"; CH="$TAPKVM_CACHE/rust/cargo"
WANT=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
if [ -x "$CH/bin/rustup" ]; then
  RV=$(RUSTUP_HOME="$RH" CARGO_HOME="$CH" "$CH/bin/rustc" --version 2>/dev/null || echo "?")
  if [[ "$RV" == *"$WANT"* ]]; then ok "rustc" "$RV"; else req "rustc ($RV, want $WANT)" "source scripts/rust-env.sh"; fi
else
  if have rustup; then ok "rustup (global)" "$(rustup --version 2>/dev/null | head -1): honours rust-toolchain.toml"
  else req "Rust toolchain" "scripts/bootstrap.sh (installs into $TAPKVM_CACHE/rust)"; fi
fi
line ""
line "Build tools"
for t in cc pkg-config git curl; do if have "$t"; then ok "$t"; else req "$t" "scripts/bootstrap.sh (system packages)"; fi; done
if have jq; then ok jq; else opt jq "needed by tests/e2e and helper scripts"; fi
if pkg-config --exists alsa 2>/dev/null || [ "$(uname -s)" = Darwin ]; then ok "ALSA headers (GUI client audio)"; else opt "ALSA headers" "install libasound2-dev / alsa-lib-devel (only for the GUI client)"; fi
line ""
line "Supply chain and packaging (optional)"
CD=$(RUSTUP_HOME="$RH" CARGO_HOME="$CH" PATH="$CH/bin:$PATH" cargo deny --version 2>/dev/null || true)
if [ -n "$CD" ]; then ok cargo-deny "$CD (scripts/check.sh runs it)"; else opt cargo-deny "scripts/bootstrap.sh --with-deny (licenses/advisories check, deny.toml)"; fi
if have dpkg-deb; then ok dpkg-deb "$(dpkg-deb --version 2>/dev/null | head -1 | sed -n 's/.*version \([^ ]*\).*/\1/p')"; else opt dpkg-deb "scripts/package.sh deb falls back to Docker"; fi
NIGHTLY=$(RUSTUP_HOME="$RH" CARGO_HOME="$CH" "$CH/bin/rustup" toolchain list 2>/dev/null | grep -c '^nightly' || true)
if [ "${NIGHTLY:-0}" -gt 0 ] && [ -x "$CH/bin/cargo-fuzz" ]; then ok "cargo-fuzz + nightly" "fuzz/ (docs/TESTING.md)"
else opt "cargo-fuzz + nightly" "rustup toolchain install nightly --profile minimal && cargo install --locked cargo-fuzz@0.13.2 (only for fuzzing)"; fi
line ""
line "Runtime tools used by the server and tests"
if have gst-launch-1.0; then
  ok gst-launch-1.0 "$(gst-launch-1.0 --version 2>/dev/null | head -1)"
  for e in videotestsrc audiotestsrc h264parse opusenc oggmux; do if gst-inspect-1.0 --exists "$e"; then ok "  gst element $e"; else req "gst element $e" "install GStreamer plugins (base/good/bad)"; fi; done
  if gst-inspect-1.0 --exists x264enc || gst-inspect-1.0 --exists openh264enc || gst-inspect-1.0 --exists vtenc_h264; then ok "  H.264 encoder (x264enc/openh264enc/vtenc_h264)"; else req "H.264 encoder" "install gstreamer plugins-ugly (x264) or openh264"; fi
  if gst-inspect-1.0 --exists timeoverlay; then ok "  gst element timeoverlay"; else opt "timeoverlay" "pango plugin; test pattern then has no clock"; fi
else
  req gst-launch-1.0 "install GStreamer tools (scripts/bootstrap.sh)"
fi
if have v4l2-ctl; then ok v4l2-ctl; else opt v4l2-ctl "v4l-utils; needed only with real capture hardware"; fi
if have oathtool; then ok oathtool; else opt oathtool "oath-toolkit; TOTP in tests/e2e (runs in Docker anyway)"; fi
if have ssh-keygen; then ok ssh-keygen; else opt ssh-keygen "openssh client; keygen feature"; fi
line ""
line "Containers (e2e tests, cross builds)"
if have docker && docker info >/dev/null 2>&1; then
  ok docker "$(docker --version)"
  if docker compose version >/dev/null 2>&1; then ok "docker compose" "$(docker compose version --short 2>/dev/null)"; else opt "docker compose" "install the compose plugin"; fi
else
  opt docker "install Docker Engine / Desktop and allow your user to run it (e2e + cross builds)"
fi
line ""
line "Project"
left=""; for d in .rust target target-cross target-cross-dev .dev .cache logs; do if [ -e "$d" ]; then left+="$d "; fi; done
if [ -z "$left" ]; then ok "project folder" "only project files (cache: $TAPKVM_CACHE)"; else opt "old folders in the project: $left" "scripts/cache-migrate.sh"; fi
tw=no; for t in "$TAPKVM_TOOLS/tailwindcss-$(sed -n 's/^TAILWIND_VERSION="\(.*\)"/\1/p' scripts/build-css.sh)-"*; do if [ -x "$t" ]; then tw=yes; fi; done
if [ "$tw" = yes ]; then ok "Tailwind CLI"; else opt "Tailwind CLI" "scripts/build-css.sh --fetch (only to change GUI styles)"; fi
gl="$TAPKVM_TOOLS/gitleaks-$(sed -n 's/^GITLEAKS_VERSION="\(.*\)"/\1/p' scripts/fetch-gitleaks.sh)"
if [ -x "$gl" ] || command -v gitleaks >/dev/null; then ok "gitleaks (secret scan in check.sh)"; else opt "gitleaks" "scripts/fetch-gitleaks.sh (the secret scan CI runs)"; fi
if [ "$(git config core.hooksPath 2>/dev/null)" = ".githooks" ]; then ok "git hooks" ".githooks"; else opt "git hooks" "scripts/install-hooks.sh"; fi
if [ -f crates/tapkvm-server/web/app.css ]; then ok "compiled GUI CSS"; else req "crates/tapkvm-server/web/app.css" "scripts/build-css.sh"; fi
line ""
if [ "$FAILS" -eq 0 ]; then line "doctor: all required tools present (report: $OUT)"; else line "doctor: $FAILS required item(s) missing (report: $OUT)"; fi
[ "$FAILS" -eq 0 ]
