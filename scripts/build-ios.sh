#!/usr/bin/env bash
# Build TapKVM for iPhone and iPad (docs/IOS.md, D231), on an Apple Silicon Mac with Xcode 26
# or newer: the Rust engine (the ios/ crate) and the SwiftUI app around it (ios/app).
#
#   scripts/build-ios.sh                     # the app for real devices
#   scripts/build-ios.sh --test [DEVICE...]  # the app's tests in the simulator. Without a name:
#                                            # one iPhone and one iPad of the newest iOS here
#   scripts/build-ios.sh --check             # build nothing: say what this Mac does not have
#
# The app for devices is an Xcode archive. Apple's rules let a device start only a signed app:
#   * with DEVELOPMENT_TEAM=<the ID of your team> the archive is signed. Sign in to Xcode with
#     your Apple account first (Xcode, Settings, Accounts). Xcode's Organizer then sends the
#     archive to TestFlight or the App Store;
#   * without it, the archive has no signature. It proves that the app builds, and no device
#     starts it.
# To try the app on your own iPhone with a free Apple account, see docs/IOS.md.
#
# Output: $TAPKVM_CACHE/ios-build (TapKVM.xcarchive, and the files of Xcode).
# The script downloads only Rust's standard library for iOS if it is missing (rustup) and the
# crates that Cargo gets for any build.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

MODE="build" DEVICES=()
while [ $# -gt 0 ]; do
  case "$1" in
    --test) MODE="test"; shift; while [ $# -gt 0 ] && [ "${1#-}" = "$1" ]; do DEVICES+=("$1"); shift; done ;;
    --check) MODE=check; shift ;;
    -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d; s/^# \{0,1\}//'; exit 0 ;;
    *) echo "error: unknown option $1 (see --help)" >&2; exit 2 ;;
  esac
done
die() { echo "error: $*" >&2; exit 1; }
[ "$(uname -s)" = Darwin ] || die "the iOS app builds only on macOS: Apple's SDK is not available for other systems"
[ "$(uname -m)" = arm64 ] || die "the iOS app builds only on an Apple Silicon Mac"
command -v cargo >/dev/null || die "Rust is not installed: see https://rustup.rs, then open a new Terminal"
# The command-line tools alone have no iOS SDK. Use Xcode, also when it is not the selected one.
if ! xcrun --sdk iphoneos --show-sdk-path >/dev/null 2>&1; then
  export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
  xcrun --sdk iphoneos --show-sdk-path >/dev/null 2>&1 || die "Xcode with the iOS SDK is missing: install Xcode from the App Store and open it one time"
fi
VERSION=$(scripts/lib/version.sh client) || die "cannot read the version of the clients"
if [ "$MODE" = test ]; then T=aarch64-apple-ios-sim; else T=aarch64-apple-ios; fi

if [ "$MODE" = test ] && [ ${#DEVICES[@]} = 0 ]; then
  while IFS= read -r d; do DEVICES+=("$d"); done < <(xcrun simctl list devices available -j | python3 -c '
import json, re, sys
found = {}
for runtime, devices in json.load(sys.stdin)["devices"].items():
    m = re.search(r"\.iOS-(\d+)-(\d+)", runtime)
    for d in devices if m else []:
        kind = d["name"].split()[0]
        found.setdefault(kind, []).append(((int(m[1]), int(m[2])), d["udid"]))
for kind in ("iPhone", "iPad"):
    if kind in found:
        print(max(found[kind], key=lambda x: x[0])[1])')
  [ ${#DEVICES[@]} = 2 ] || die "no simulator of an iPhone and an iPad is here: add one in Xcode (Settings, Components)"
fi
if [ "$MODE" = check ]; then echo "this Mac can build TapKVM $VERSION for iOS ($(xcodebuild -version | head -1))"; exit 0; fi

rustup target list --installed 2>/dev/null | grep -qx "$T" || rustup target add "$T" \
  || die "Rust's standard library for $T is missing and rustup could not add it"
OUT="${TAPKVM_CACHE:-$HOME/.cache/tapkvm}/ios-build"; mkdir -p "$OUT"
MIN=$(sed -n 's/^IPHONEOS_DEPLOYMENT_TARGET = //p' ios/app/App.xcconfig)
echo "==> the engine for $T (iOS $MIN and later)"
IPHONEOS_DEPLOYMENT_TARGET=$MIN cargo build --profile release-ios --locked -p tapkvm-ios --target "$T" --target-dir "$OUT/engine"
A=(-project ios/app/TapKVM.xcodeproj -scheme TapKVM -derivedDataPath "$OUT/xcode"
   "TAPKVM_LIB=$OUT/engine/$T/release-ios" "MARKETING_VERSION=$VERSION" "CURRENT_PROJECT_VERSION=${BUILD_NUMBER:-1}")

# run NAME COMMAND...: the output goes to a file, and its errors to the screen.
run() {
  local log="$OUT/$1.log"; shift
  if "$@" > "$log" 2>&1; then return 0; fi
  { grep -E 'error:|✘|failed' "$log" || tail -40 "$log"; } | sort -u | head -60 >&2
  echo "error: see $log" >&2; return 1
}

if [ "$MODE" = test ]; then
  echo "==> the app and its tests, version $VERSION"
  run build xcodebuild build-for-testing "${A[@]}" -destination 'generic/platform=iOS Simulator'
  for d in "${DEVICES[@]}"; do
    case "$d" in *-*-*-*-*) to="id=$d" ;; *) to="name=$d" ;; esac
    n=${d//[^A-Za-z0-9]/}; rm -rf "${OUT:?}/${n:?}.xcresult"
    run "test-$n" xcodebuild test-without-building "${A[@]}" -resultBundlePath "$OUT/$n.xcresult" -destination "platform=iOS Simulator,$to"
    # A run without tests also ends well.
    sum=$(grep -oE 'Test run with [1-9][0-9]* tests.* passed' "$OUT/test-$n.log" | tail -1) || die "no test ran on $d: see $OUT/test-$n.log"
    echo "$d: $sum"
  done
  exit 0
fi

if [ -n "${DEVELOPMENT_TEAM:-}" ]; then
  SIGN=("DEVELOPMENT_TEAM=$DEVELOPMENT_TEAM" -allowProvisioningUpdates); SIGNED="signed for team $DEVELOPMENT_TEAM"
else
  SIGN=(CODE_SIGNING_ALLOWED=NO); SIGNED="not signed: no device starts it"
fi
echo "==> the app for devices, version $VERSION"
rm -rf "${OUT:?}/TapKVM.xcarchive"
run archive xcodebuild archive "${A[@]}" -destination 'generic/platform=iOS' -archivePath "$OUT/TapKVM.xcarchive" "${SIGN[@]}"
APP="$OUT/TapKVM.xcarchive/Products/Applications/TapKVM.app"
got=$(plutil -extract CFBundleShortVersionString raw "$APP/Info.plist")
[ "$got" = "$VERSION" ] || die "the app says version $got, not $VERSION"
[ "$(plutil -extract MinimumOSVersion raw "$APP/Info.plist")" = "$MIN" ] || die "the app does not start on iOS $MIN"
file "$APP/TapKVM" | grep -q "Mach-O 64-bit executable arm64" || die "the app is not for arm64"
echo "done: $OUT/TapKVM.xcarchive ($SIGNED)"
