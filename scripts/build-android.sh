#!/usr/bin/env bash
# Build TapKVM for Android (docs/ANDROID.md, D166): the Rust engine (the
# android/ crate) for 64-bit ARM phones and tablets (arm64-v8a) and x86-64
# (emulators, Chromebooks), and the Kotlin and Jetpack Compose app around it
# (android/app), built by Gradle into one APK, then signed with apksigner.
# Output (the dist/ layout, scripts/lib/dist.sh):
#
#   dist/<variant>/bin/android/tapkvm-android.apk, SHA256SUMS, VARIANT
#
#   scripts/build-android.sh [--variant prod|dev]
#   scripts/build-android.sh --setup     # install what it needs (below), then stop
#   scripts/build-android.sh --lint      # clippy for Android and the app's JVM tests;
#                                        # warnings fail it (check.sh); exits 3 when
#                                        # the tools are not installed
#   scripts/build-android.sh --ui-tests  # the sound tests of the engine and the app's screen
#                                        # tests on a running emulator or phone (adb);
#                                        # exits 3 when none is there
#   scripts/build-all.sh android         # the same, through the build script
#
# Needs, found in this order:
#   * the Android SDK: $ANDROID_HOME, else $TAPKVM_CACHE/android/sdk, with
#     build-tools and the platform in PLATFORM below;
#   * the NDK: $ANDROID_NDK_HOME, else the newest $ANDROID_HOME/ndk/*;
#   * cargo-ndk and the two Rust targets (in the project's toolchain);
#   * a JDK 17 or newer: $JAVA_HOME, else javac on the PATH, else the one that
#     comes with Android Studio;
#   * Gradle's files in $TAPKVM_CACHE/gradle. The build runs offline; --setup
#     downloads them, and android/gradle/verification-metadata.xml holds the
#     SHA-256 of each one, so Gradle refuses any other file.
# --setup installs the Rust parts, into $TAPKVM_CACHE/android/sdk Google's
# command-line tools, the SDK parts and the NDK, and Gradle's files. Google's SDK
# licences are shown and you accept them yourself (sdkmanager --licenses).
#
# Signing: with TAPKVM_ANDROID_KEYSTORE (a keystore file),
# TAPKVM_ANDROID_KEYSTORE_PASS and TAPKVM_ANDROID_KEY_ALIAS (default tapkvm)
# the APK is signed with that release key; without them with a local test key
# ($TAPKVM_CACHE/android/debug.keystore, made on first use), and VARIANT says
# signed=test. Android installs an update only when it is signed with the same
# key as the installed app.
set -euo pipefail
for a in "$@"; do
  case "$a" in -h|--help) sed -n '2,/^set -euo pipefail/{/^set -euo pipefail/!p}' "$0"; exit 0 ;; esac
done
cd "$(dirname "$0")/.."
# shellcheck source=scripts/rust-env.sh
source scripts/rust-env.sh >/dev/null
# shellcheck source=scripts/lib/dist.sh
source scripts/lib/dist.sh

VARIANT=prod SETUP=0 LINT=0 UI=0
while [ $# -gt 0 ]; do
  case "$1" in
    --variant) VARIANT="${2:-}"; shift 2 ;;
    --variant=*) VARIANT="${1#*=}"; shift ;;
    --setup) SETUP=1; shift ;;
    --lint) LINT=1; shift ;;
    --ui-tests) UI=1; shift ;;
    # Options of scripts/build-all.sh that mean nothing here.
    --jobs|--max-load) shift 2 ;;
    --jobs=*|--max-load=*|--no-gui) shift ;;
    *) echo "error: unknown argument '$1' (--help)" >&2; exit 2 ;;
  esac
done
dist_variant_dir "$VARIANT" >/dev/null || exit 2

ABIS=(arm64-v8a x86_64)
RUST_TARGETS=(aarch64-linux-android x86_64-linux-android)
CARGO_NDK_VERSION=4.1.2
API=33                 # minimum Android 13 (android/app/build.gradle.kts, minSdk)
PLATFORM=android-37.2  # compileSdk 37.2 (the Compose libraries need it)
BUILD_TOOLS=37.0.0
NDK=29.0.14206865
A="$TAPKVM_CACHE/android"
export ANDROID_HOME="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$A/sdk}}"
export GRADLE_USER_HOME="${GRADLE_USER_HOME:-$TAPKVM_CACHE/gradle}"
# --project-cache-dir: Gradle's project files beside its other files, not in android/.gradle.
GRADLE=(android/gradlew -p android --no-daemon --console=plain --project-cache-dir "$TAPKVM_CACHE/android-gradle-project")
APP_OUT="$TAPKVM_CACHE/android-build/app"

need() {
  if [ "$LINT" = 1 ] || [ "$UI" = 1 ]; then echo "skipped: $1 (scripts/build-android.sh --setup installs it)"; exit 3; fi
  echo "error: $1 (scripts/build-android.sh --setup installs it)" >&2; exit 1
}

# A JDK: $JAVA_HOME, the PATH, then Android Studio's own.
find_jdk() {
  local j
  for j in "${JAVA_HOME:-}" "$(dirname "$(dirname "$(readlink -f "$(command -v javac || echo /nonexistent)")")")" \
    "$HOME/.local/opt/android-studio/jbr" /opt/android-studio/jbr /snap/android-studio/current/jbr; do
    if [ -n "$j" ] && [ -x "$j/bin/javac" ]; then echo "$j"; return 0; fi
  done
  return 1
}
JDK=$(find_jdk) || need "no JDK (17 or newer: set JAVA_HOME, or install Android Studio)"
export JAVA_HOME="$JDK"

if [ "$SETUP" = 1 ]; then
  rustup target add "${RUST_TARGETS[@]}"
  cargo ndk --version 2>/dev/null | grep -q " $CARGO_NDK_VERSION" || cargo install --locked "cargo-ndk@$CARGO_NDK_VERSION"
  SM="$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager"
  if [ ! -x "$SM" ]; then
    # Google's command-line tools 24.0, checked against the size and SHA-1 that Google's
    # package list (repository2-3.xml) gives for them: it publishes no other checksum.
    url=https://dl.google.com/android/repository/commandlinetools-linux-17093898_latest.zip
    size=172115615 sum=004febf4fc1c08a429c3a8bb9811ce5b48c69652
    mkdir -p "$ANDROID_HOME/cmdline-tools"; tmp=$(mktemp -d)
    curl -fsSL --proto '=https' -o "$tmp/clt.zip" "$url"
    if [ "$(wc -c < "$tmp/clt.zip")" != "$size" ] || ! echo "$sum  $tmp/clt.zip" | sha1sum -c - >/dev/null; then
      echo "error: the command-line tools differ from what Google's package list gives" >&2; exit 1
    fi
    unzip -q "$tmp/clt.zip" -d "$tmp" && rm -rf "$ANDROID_HOME/cmdline-tools/latest" && mv "$tmp/cmdline-tools" "$ANDROID_HOME/cmdline-tools/latest"
    rm -rf "$tmp"
  fi
  "$SM" --sdk_root="$ANDROID_HOME" --licenses
  "$SM" --sdk_root="$ANDROID_HOME" "platform-tools" "build-tools;$BUILD_TOOLS" "platforms;$PLATFORM" "ndk;$NDK"
  # Gradle's files, checked against android/gradle/verification-metadata.xml.
  "${GRADLE[@]}" :app:assembleProdRelease :app:assembleDevRelease :app:testProdDebugUnitTest :app:assembleProdDebugAndroidTest
  echo "done: the Android SDK in $ANDROID_HOME and Gradle's files in $GRADLE_USER_HOME"
  exit 0
fi

[ -d "$ANDROID_HOME/platforms/$PLATFORM" ] || need "no Android SDK with $PLATFORM in $ANDROID_HOME"
BT="$ANDROID_HOME/build-tools/$BUILD_TOOLS"
[ -x "$BT/apksigner" ] || need "no build-tools $BUILD_TOOLS in $ANDROID_HOME"
# newest DIR: the newest version folder in DIR (folders or links to them).
newest() { local d; for d in "$1"/*/; do [ -d "$d" ] && echo "${d%/}"; done | sort -V | tail -1; }
if [ -z "${ANDROID_NDK_HOME:-}" ]; then
  ANDROID_NDK_HOME=$(newest "$ANDROID_HOME/ndk")
fi
[ -n "${ANDROID_NDK_HOME:-}" ] && [ -d "$ANDROID_NDK_HOME/toolchains" ] || need "no Android NDK"
export ANDROID_NDK_HOME
cargo ndk --version >/dev/null 2>&1 || need "cargo-ndk is not installed"
for t in "${RUST_TARGETS[@]}"; do
  rustup target list --installed | grep -qx "$t" || need "the Rust target $t is not installed"
done
[ -d "$GRADLE_USER_HOME/caches" ] || need "no Gradle files in $GRADLE_USER_HOME"
# Offline: every file comes from the cache that --setup filled. CI fills it as it builds.
[ "${CI:-}" = true ] || GRADLE+=(--offline)

export CARGO_TARGET_DIR="$TAPKVM_CACHE/target-android"
if [ "$LINT" = 1 ]; then
  # Our crate's lints only (cargo caps those of dependencies), as on Linux.
  cargo ndk -t arm64-v8a -P "$API" clippy --locked -p tapkvm-mobile -p tapkvm-android -- -D warnings
  # The app: Kotlin warnings fail the build (allWarningsAsErrors), and its JVM tests.
  "${GRADLE[@]}" -q :app:testProdDebugUnitTest :app:testDevDebugUnitTest
  echo "ok"; exit 0
fi

if [ "$UI" = 1 ]; then
  ADB="$ANDROID_HOME/platform-tools/adb"
  if [ ! -x "$ADB" ] || ! "$ADB" get-state >/dev/null 2>&1; then echo "skipped: no emulator or phone on adb"; exit 3; fi
  # The engine's tests that need Android itself: its Opus decoder and its sound device (android/src/sound_sys.rs).
  abi=$("$ADB" shell getprop ro.product.cpu.abi | tr -d '\r')
  case "$abi" in
    arm64-v8a) triple=aarch64-linux-android ;;
    x86_64) triple=x86_64-linux-android ;;
    *) echo "error: the ABI $abi is not supported" >&2; exit 1 ;;
  esac
  made=$(cargo ndk-test --target "$abi" --platform "$API" --link-cxx-shared --locked --lib --no-run -p tapkvm-android 2>&1) || { printf '%s\n' "$made" >&2; exit 1; }
  bin=$(sed -nE 's/.*Executable unittests [^(]*\((.*)\).*/\1/p' <<<"$made" | tail -1)
  [ -x "$bin" ] || { echo "error: no engine tests for $abi" >&2; exit 1; }
  on=/data/local/tmp/tapkvm-tests
  "$ADB" shell "rm -rf $on; mkdir $on"
  "$ADB" push -q "$bin" "$on/tests"
  "$ADB" push -q "$(find "$ANDROID_NDK_HOME/toolchains" -path "*/$triple/libc++_shared.so" | head -1)" "$on/"
  engine=$("$ADB" shell "cd $on && chmod 755 tests && LD_LIBRARY_PATH=. ./tests --nocapture --test-threads=1 sound_sys 2>&1; echo rc=\$?") || true
  "$ADB" shell "rm -rf $on"
  printf '%s\n' "$engine" | grep -E '^test |packets,|panicked|assert' || true
  if ! grep -q '^rc=0' <<<"$engine" || ! grep -qE '^test result: ok\. [1-9]' <<<"$engine"; then
    printf '%s\n' "$engine" >&2
    echo "error: the engine tests on Android failed" >&2
    exit 1
  fi
  # The screen tests use the fake engine (no native library); the dev flavour installs beside the released app.
  # Gradle also reports success when it could not install the app: count the tests that ran.
  RESULTS="$APP_OUT/outputs/androidTest-results/connected"; rm -rf "$RESULTS"
  "${GRADLE[@]}" -q :app:connectedDevDebugAndroidTest
  ran=$(find "$RESULTS" -name 'TEST-*.xml' -exec grep -h '<testcase' {} + 2>/dev/null | wc -l)
  if [ "$ran" -lt 1 ]; then echo "error: no screen test ran (see the lines above)" >&2; exit 1; fi
  # The finished app with its engine: it opens and stays open. The tests above make the parts one by one.
  scripts/build-android.sh --variant dev >/dev/null
  "$ADB" install -r "$(dist_bin dev android)/tapkvm-android.apk" >/dev/null
  "$ADB" logcat -b crash -c
  "$ADB" shell am start -W -S -n org.tapkvm.android.dev/org.tapkvm.android.TapKvmActivity >/dev/null
  sleep 3
  if ! "$ADB" shell pidof org.tapkvm.android.dev >/dev/null || "$ADB" logcat -b crash -d | grep -q 'Process: org.tapkvm.android.dev'; then
    "$ADB" logcat -b crash -d | grep -E 'FATAL|Caused|at org.tapkvm' >&2 || true
    echo "error: the app does not stay open" >&2
    exit 1
  fi
  echo "ok: $ran screen tests, and the app opens"; exit 0
fi

# The version: the workspace's (versionName), and as a number Android compares
# (versionCode: 1.2.3 -> 10203; a pre-release 1.2.3-rc.1 shares its release's number
# and is installed over by it only after uninstalling).
VERSION=$(scripts/lib/version.sh client)
IFS=. read -r MA MI PA <<<"${VERSION%%[-+]*}"
[ "$MI" -lt 100 ] && [ "$PA" -lt 100 ] || { echo "error: version $VERSION does not fit versionCode (minor and patch below 100)" >&2; exit 1; }
CODE=$((MA * 10000 + MI * 100 + PA))
COMMIT=$(git rev-parse --short=12 HEAD 2>/dev/null || echo none)
[ -z "$(git status --porcelain 2>/dev/null)" ] || COMMIT="$COMMIT.dirty"
echo "==> TapKVM for Android $VERSION (versionCode $CODE), $VARIANT, commit $COMMIT"
echo "    SDK $ANDROID_HOME, build-tools $BUILD_TOOLS, NDK ${ANDROID_NDK_HOME##*/}, JDK $JAVA_HOME"

# The dev build (D162): sample boxes for trying the screens, under its own app id
# (org.tapkvm.android.dev) and name (TapKVM dev), so it installs beside the released app.
FEATURES=() FEATURE_LIST=""
if [ "$VARIANT" = dev ]; then FEATURES=(--features samples) FEATURE_LIST=samples; fi
FLAVOUR=$VARIANT
TASK="assemble${FLAVOUR^}Release"
JNI="$CARGO_TARGET_DIR/jni/$VARIANT"; rm -rf "$JNI"; mkdir -p "$JNI"
NDK_ARGS=(); for a in "${ABIS[@]}"; do NDK_ARGS+=(-t "$a"); done
# --link-libcxx-shared: openh264 is C++ and needs libc++_shared.so beside the engine.
# --profile release-android: as release, but a panic unwinds (Cargo.toml).
cargo ndk --link-libcxx-shared "${NDK_ARGS[@]}" -P "$API" -o "$JNI" build --locked --profile release-android -p tapkvm-android "${FEATURES[@]}"
for a in "${ABIS[@]}"; do [ -f "$JNI/$a/libtapkvm_android.so" ] || { echo "error: no library for $a" >&2; exit 1; }; done

"${GRADLE[@]}" -q ":app:$TASK" -Ptapkvm.version="$VERSION" -Ptapkvm.code="$CODE" "-Ptapkvm.jni.$VARIANT=$JNI"
UNSIGNED="$APP_OUT/outputs/apk/$FLAVOUR/release/app-$FLAVOUR-release-unsigned.apk"
[ -f "$UNSIGNED" ] || { echo "error: Gradle made no $UNSIGNED" >&2; exit 1; }
for a in "${ABIS[@]}"; do
  unzip -l "$UNSIGNED" "lib/$a/libtapkvm_android.so" >/dev/null || { echo "error: the APK has no engine for $a" >&2; exit 1; }
done
W="$CARGO_TARGET_DIR/apk"; rm -rf "$W"; mkdir -p "$W"
# -P 16: native libraries aligned to 16 KB pages (Android 15 and newer require it).
"$BT/zipalign" -f -P 16 4 "$UNSIGNED" "$W/aligned.apk"

if [ -n "${TAPKVM_ANDROID_KEYSTORE:-}" ]; then
  [ -n "${TAPKVM_ANDROID_KEYSTORE_PASS:-}" ] || { echo "error: TAPKVM_ANDROID_KEYSTORE_PASS is not set" >&2; exit 1; }
  SIGNED="release"
  "$BT/apksigner" sign --ks "$TAPKVM_ANDROID_KEYSTORE" --ks-pass env:TAPKVM_ANDROID_KEYSTORE_PASS \
    --ks-key-alias "${TAPKVM_ANDROID_KEY_ALIAS:-tapkvm}" --out "$W/tapkvm-android.apk" "$W/aligned.apk"
else
  SIGNED="test"
  KS="$A/debug.keystore"
  if [ ! -f "$KS" ]; then
    mkdir -p "$A"
    "$JAVA_HOME/bin/keytool" -genkeypair -keystore "$KS" -storepass android -keypass android -alias debug -keyalg RSA -keysize 2048 \
      -validity 3650 -dname "CN=TapKVM test key" >/dev/null 2>&1 || { echo "error: keytool could not make the test key" >&2; exit 1; }
  fi
  "$BT/apksigner" sign --ks "$KS" --ks-pass pass:android --out "$W/tapkvm-android.apk" "$W/aligned.apk"
fi
"$BT/apksigner" verify "$W/tapkvm-android.apk"

OUT=$(dist_bin "$VARIANT" android)
rm -rf "$OUT"; mkdir -p "$OUT"
cp "$W/tapkvm-android.apk" "$OUT/"
printf '%s\nfeatures=%s\nversion=%s\ncommit=%s\nsigned=%s\n' "$VARIANT" "$FEATURE_LIST" "$VERSION" "$COMMIT" "$SIGNED" > "$OUT/VARIANT"
(cd "$OUT" && sha256sum tapkvm-android.apk > SHA256SUMS)
echo "done: $OUT/tapkvm-android.apk ($(du -h "$OUT/tapkvm-android.apk" | cut -f1), signed with the $SIGNED key)"
