#!/usr/bin/env bash
# Tests of the Arduino sketch on a PC: the sketch itself, with a pretend board (board.h).
# It proves the rules of the sketch, and not that it compiles for a board.
set -euo pipefail
cd "$(dirname "$0")"
command -v g++ >/dev/null || { echo "Arduino sketch: skipped (no g++ here)"; exit 0; }
T=$(mktemp -d); trap 'rm -rf "${T:?}"' EXIT
cp board.h "$T/Arduino.h"; cp board.h "$T/HID.h"
g++ -std=c++17 -Wall -Wextra -Werror -I"$T" -o "$T/test" test.cpp
"$T/test"
