#!/usr/bin/env bash
# Environment report: what this machine has for TapKVM development, with fixes.
#   scripts/doctor.sh          # human-readable; exit 1 if something REQUIRED is missing
#   scripts/doctor.sh --quiet  # only problems
# Writes a copy to logs/doctor-<host>.log (attach it when asking for help).
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; cd "$ROOT"
QUIET=0; [ "${1:-}" = "--quiet" ] && QUIET=1
mkdir -p logs
OUT="logs/doctor-$(hostname 2>/dev/null || echo host).log"
: > "$OUT"
FAILS=0
line() { printf '%s\n' "$*" | tee -a "$OUT" >/dev/null; [ "$QUIET" = 0 ] && printf '%s\n' "$*"; return 0; }
ok()   { line "  ok    $1  ${2:-}"; }
opt()  { printf '  --    %s  (optional) fix: %s\n' "$1" "$2" | tee -a "$OUT"; }
req()  { FAILS=$((FAILS + 1)); printf '  FAIL  %s  fix: %s\n' "$1" "$2" | tee -a "$OUT"; }
have() { command -v "$1" >/dev/null 2>&1; }

line "TapKVM doctor — $(date -u +%FT%TZ) — $(uname -srm)"
line "repo $ROOT  commit $(git rev-parse --short HEAD 2>/dev/null || echo none)  branch $(git branch --show-current 2>/dev/null || echo -)"
line ""
line "Rust (project-local via scripts/rust-env.sh)"
WANT=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
if [ -x .rust/cargo/bin/rustup ]; then
  RV=$(RUSTUP_HOME=.rust/rustup CARGO_HOME=.rust/cargo .rust/cargo/bin/rustc --version 2>/dev/null || echo "?")
  [[ "$RV" == *"$WANT"* ]] && ok "rustc" "$RV" || req "rustc ($RV, want $WANT)" "source scripts/rust-env.sh"
else
  if have rustup; then ok "rustup (global)" "$(rustup --version 2>/dev/null | head -1) — honours rust-toolchain.toml"
  else req "Rust toolchain" "scripts/bootstrap.sh (installs into .rust/)"; fi
fi
line ""
line "Build tools"
for t in cc pkg-config git curl; do have "$t" && ok "$t" || req "$t" "scripts/bootstrap.sh (system packages)"; done
have python3 && ok python3 || opt python3 "needed by scripts/upgrade-deps.py"
have jq && ok jq || opt jq "needed by tests/e2e and helper scripts"
if pkg-config --exists alsa 2>/dev/null || [ "$(uname -s)" = Darwin ]; then ok "ALSA headers (GUI client audio)"; else opt "ALSA headers" "install libasound2-dev / alsa-lib-devel (only for the GUI client)"; fi
line ""
line "Supply chain and packaging (optional)"
CD=$(RUSTUP_HOME=.rust/rustup CARGO_HOME=.rust/cargo PATH=".rust/cargo/bin:$PATH" cargo deny --version 2>/dev/null || true)
[ -n "$CD" ] && ok cargo-deny "$CD (scripts/check.sh runs it)" || opt cargo-deny "scripts/bootstrap.sh --with-deny (licenses/advisories check, deny.toml)"
have dpkg-deb && ok dpkg-deb "$(dpkg-deb --version 2>/dev/null | head -1 | sed -n 's/.*version \([^ ]*\).*/\1/p')" || opt dpkg-deb "scripts/package.sh deb falls back to Docker"
NIGHTLY=$(RUSTUP_HOME=.rust/rustup CARGO_HOME=.rust/cargo .rust/cargo/bin/rustup toolchain list 2>/dev/null | grep -c '^nightly' || true)
if [ "${NIGHTLY:-0}" -gt 0 ] && [ -x .rust/cargo/bin/cargo-fuzz ]; then ok "cargo-fuzz + nightly" "fuzz/ (docs/TESTING.md)"
else opt "cargo-fuzz + nightly" "rustup toolchain install nightly --profile minimal && cargo install --locked cargo-fuzz@0.13.2 (only for fuzzing)"; fi
line ""
line "Runtime tools used by the server and tests"
if have gst-launch-1.0; then
  ok gst-launch-1.0 "$(gst-launch-1.0 --version 2>/dev/null | head -1)"
  for e in videotestsrc audiotestsrc h264parse opusenc oggmux; do gst-inspect-1.0 --exists "$e" && ok "  gst element $e" || req "gst element $e" "install GStreamer plugins (base/good/bad)"; done
  if gst-inspect-1.0 --exists x264enc || gst-inspect-1.0 --exists openh264enc || gst-inspect-1.0 --exists vtenc_h264; then ok "  H.264 encoder (x264enc/openh264enc/vtenc_h264)"; else req "H.264 encoder" "install gstreamer plugins-ugly (x264) or openh264"; fi
  gst-inspect-1.0 --exists timeoverlay && ok "  gst element timeoverlay" || opt "timeoverlay" "pango plugin; test pattern then has no clock"
else
  req gst-launch-1.0 "install GStreamer tools (scripts/bootstrap.sh)"
fi
have v4l2-ctl && ok v4l2-ctl || opt v4l2-ctl "v4l-utils; needed only with real capture hardware"
have oathtool && ok oathtool || opt oathtool "oath-toolkit; TOTP in tests/e2e (runs in Docker anyway)"
have ssh-keygen && ok ssh-keygen || opt ssh-keygen "openssh client; keygen feature"
line ""
line "Containers (e2e tests, cross builds)"
if have docker && docker info >/dev/null 2>&1; then
  ok docker "$(docker --version)"
  docker compose version >/dev/null 2>&1 && ok "docker compose" "$(docker compose version --short 2>/dev/null)" || opt "docker compose" "install the compose plugin"
else
  opt docker "install Docker Engine / Desktop and allow your user to run it (e2e + cross builds)"
fi
line ""
line "Project"
[ -x "tools/tailwindcss-$(sed -n 's/^TAILWIND_VERSION="\(.*\)"/\1/p' scripts/build-css.sh)-"* ] 2>/dev/null && ok "Tailwind CLI" || opt "Tailwind CLI" "scripts/build-css.sh --fetch (only to change GUI styles)"
[ "$(git config core.hooksPath 2>/dev/null)" = ".githooks" ] && ok "git hooks" ".githooks" || opt "git hooks" "scripts/install-hooks.sh"
[ -f crates/tapkvm-server/web/app.css ] && ok "compiled GUI CSS" || req "crates/tapkvm-server/web/app.css" "scripts/build-css.sh"
line ""
if [ "$FAILS" -eq 0 ]; then line "doctor: all required tools present (report: $OUT)"; else line "doctor: $FAILS required item(s) missing (report: $OUT)"; fi
[ "$FAILS" -eq 0 ]
