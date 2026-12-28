#!/usr/bin/env bash
# =============================================================================
# TapKVM: test H.264 encoders with TapKVM's own pipeline        docs/HARDWARE.md
# =============================================================================
#   scripts/encoder-test.sh                    # every encoder GStreamer has here
#   scripts/encoder-test.sh nvenc va x264      # only these (names as in
#                                              # [video] encoder, D47/D48)
#   TAPKVM_BIN=/usr/local/bin/tapkvm-server scripts/encoder-test.sh   # on a device
#
# For each encoder it asks `tapkvm-server pipeline` for the exact command line
# TapKVM would run (test pattern source, quality level 0), replaces the live
# output with 300 frames to a file, runs it, and decodes the file with
# ffprobe. PASS = exit 0 and every frame decodes at the expected size.
# It also prints the measured bitrate next to the target, because an encoder
# that ignores the bitrate (Vulkan in D48) still "works" but floods Wi-Fi.
#
# Needs: gst-launch-1.0, ffprobe (ffmpeg), and an tapkvm-server binary
# (default: $CARGO_TARGET_DIR/debug/tapkvm-server, built by `cargo build -p tapkvm-server`).
# Changes nothing: config and output go to a temporary directory.
# It runs without LIBVA_DRIVER_NAME, as the first test of the server does: this
# variable can hide a GPU (docs/HARDWARE.md).
# =============================================================================
set -u
unset LIBVA_DRIVER_NAME
cd "$(dirname "$0")/../.." || exit 1
# shellcheck source=scripts/paths.sh
source scripts/paths.sh
BIN=${TAPKVM_BIN:-$CARGO_TARGET_DIR/debug/tapkvm-server}
FRAMES=300
[ -x "$BIN" ] || { echo "no $BIN: run cargo build -p tapkvm-server or set TAPKVM_BIN"; exit 2; }
for t in gst-launch-1.0 gst-inspect-1.0 ffprobe; do
  command -v "$t" >/dev/null || { echo "missing $t"; exit 2; }
done
TMP=$(mktemp -d); trap 'rm -rf "$TMP"' EXIT

# TapKVM encoder name -> GStreamer element (keep in step with Encoder::element()).
declare -A ELEMENT=(
  [v4l2]=v4l2h264enc [mpp]=mpph264enc [jetson]=nvv4l2h264enc [imx]=vpuenc_h264
  [nvenc]=nvh264enc [va]=vah264enc [valp]=vah264lpenc [qsv]=qsvh264enc
  [vulkan]=vulkanh264enc [x264]=x264enc [openh264]=openh264enc
)
ORDER=(v4l2 mpp jetson imx nvenc va valp qsv vulkan x264 openh264)
if [ $# -gt 0 ]; then WANT=("$@"); else
  WANT=(); for e in "${ORDER[@]}"; do gst-inspect-1.0 --exists "${ELEMENT[$e]}" && WANT+=("$e"); done
fi
[ ${#WANT[@]} -gt 0 ] || { echo "no H.264 encoder found in GStreamer"; exit 1; }

FAILED=0
printf "%-9s %-6s %-12s %-10s %s\n" encoder result frames kbit/s note
for e in "${WANT[@]}"; do
  [ -n "${ELEMENT[$e]:-}" ] || { printf "%-9s %-6s unknown encoder name\n" "$e" SKIP; continue; }
  # An own data folder: the settings that are saved on this machine must not count here.
  printf '[server]\ndata_dir = "%s"\n[video]\nencoder = "%s"\n' "$TMP/data" "$e" > "$TMP/$e.toml"
  OUT=$(TAPKVM_CONFIG="$TMP/$e.toml" "$BIN" pipeline --backend test 2>"$TMP/$e.cfgerr")
  # First line: "# backend test, encoder <name>"; must be what we asked for.
  GOT=$(sed -n '1s/.*encoder //p' <<<"$OUT")
  if [ "$GOT" != "$e" ]; then
    printf "%-9s %-6s %-12s %-10s %s\n" "$e" FAIL - - "tapkvm-server chose '$GOT' instead"; FAILED=1; continue
  fi
  HDR=$(awk '/^# level 0:/{print; exit}' <<<"$OUT")          # "# level 0: 1920x1080@30 6000 kbps"
  CMD=$(awk '/^# level 0:/{getline; print; exit}' <<<"$OUT")
  SIZE=$(sed -E 's/.*: ([0-9]+x[0-9]+)@([0-9]+) ([0-9]+) kbps/\1/' <<<"$HDR")
  FPS=$(sed -E 's/.*@([0-9]+) .*/\1/' <<<"$HDR")
  TARGET=$(sed -E 's/.* ([0-9]+) kbps/\1/' <<<"$HDR")
  CMD=${CMD/is-live=true/is-live=true num-buffers=$FRAMES}
  CMD=${CMD/fdsink fd=1 sync=false/filesink location=$TMP/$e.h264}
  # shellcheck disable=SC2086  # the pipeline is a word list, as TapKVM runs it
  timeout 120 $CMD >"$TMP/$e.err" 2>&1; RC=$?
  INFO=$(ffprobe -v error -count_frames -select_streams v:0 \
    -show_entries stream=nb_read_frames,width,height -of csv=p=0 "$TMP/$e.h264" 2>/dev/null)
  W=$(cut -d, -f1 <<<"$INFO"); H=$(cut -d, -f2 <<<"$INFO"); N=$(cut -d, -f3 <<<"$INFO")
  BYTES=$(stat -c %s "$TMP/$e.h264" 2>/dev/null || echo 0)
  KBPS=$(( BYTES * 8 * FPS / FRAMES / 1000 ))
  NOTE="target $TARGET"
  if [ "$RC" = 0 ] && [ "${N:-0}" = "$FRAMES" ] && [ "${W}x${H}" = "$SIZE" ]; then RES=PASS
  else RES=FAIL; FAILED=1; NOTE="exit $RC; $(grep -m1 -iE 'error|abort|double free' "$TMP/$e.err" | cut -c1-80)"; fi
  # Flag a bitrate far above the target (the test pattern is simple, so far below is normal).
  [ "$RES" = PASS ] && [ "$KBPS" -gt $(( TARGET * 2 )) ] && NOTE="$NOTE: IGNORES BITRATE"
  printf "%-9s %-6s %-12s %-10s %s\n" "$e" "$RES" "${N:-0}/$FRAMES" "$KBPS" "$NOTE"
done
exit $FAILED
