#!/usr/bin/env bash
# Build TapKVM for Android (docs/ANDROID.md, D157): the android/ crate for
# 64-bit ARM phones and tablets (arm64-v8a) and x86-64 (emulators,
# Chromebooks), packed with its manifest and resources into one APK, without
# Gradle: cargo-ndk, javac and d8 (the small Java activity:
# android/java/), aapt2, zipalign, apksigner. Output (the dist/ layout,
# scripts/lib/dist.sh):
#
#   dist/<variant>/bin/android/tapkvm-android.apk, SHA256SUMS, VARIANT
#
#   scripts/build-android.sh [--variant prod|dev]
#   scripts/build-android.sh --setup     # install what it needs (below), then stop
#   scripts/build-android.sh --lint      # clippy for Android, warnings fail it (check.sh);
#                                        # exits 3 when the tools are not installed
#   scripts/build-all.sh android         # the same, through the build script
#
# Needs, found in this order:
#   * the Android SDK: $ANDROID_HOME, else $TAPKVM_CACHE/android/sdk, with
#     build-tools and platforms;android-36;
#   * the NDK: $ANDROID_NDK_HOME, else the newest $ANDROID_HOME/ndk/*;
#   * cargo-ndk and the two Rust targets (in the project's toolchain);
#   * a Java compiler (JDK 17 or newer): $JAVA_HOME, else javac on the PATH,
#     else the one that comes with Android Studio.
# --setup installs the Rust parts, and into $TAPKVM_CACHE/android/sdk Google's
# command-line tools, the SDK parts and the NDK; Google's SDK licences are
# shown and you accept them yourself (sdkmanager --licenses).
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

VARIANT=prod SETUP=0 LINT=0
while [ $# -gt 0 ]; do
  case "$1" in
    --variant) VARIANT="${2:-}"; shift 2 ;;
    --variant=*) VARIANT="${1#*=}"; shift ;;
    --setup) SETUP=1; shift ;;
    --lint) LINT=1; shift ;;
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
API=33            # minimum Android 13 (android/AndroidManifest.xml)
PLATFORM=android-36
A="$TAPKVM_CACHE/android"
export ANDROID_HOME="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$A/sdk}}"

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
  "$SM" --sdk_root="$ANDROID_HOME" "platform-tools" "build-tools;36.0.0" "platforms;$PLATFORM" "ndk;29.0.14206865"
  echo "done: the Android SDK in $ANDROID_HOME; build with scripts/build-android.sh"
  exit 0
fi

need() {
  if [ "$LINT" = 1 ]; then echo "skipped: $1 (scripts/build-android.sh --setup installs it)"; exit 3; fi
  echo "error: $1 (scripts/build-android.sh --setup installs it)" >&2; exit 1
}
[ -d "$ANDROID_HOME/platforms/$PLATFORM" ] || need "no Android SDK with $PLATFORM in $ANDROID_HOME"
# The newest build-tools and NDK present.
# newest DIR: the newest version folder in DIR (folders or links to them).
newest() { local d; for d in "$1"/*/; do [ -d "$d" ] && echo "${d%/}"; done | sort -V | tail -1; }
BT=$(newest "$ANDROID_HOME/build-tools")
[ -n "$BT" ] && [ -x "$BT/aapt2" ] || need "no build-tools in $ANDROID_HOME"
if [ -z "${ANDROID_NDK_HOME:-}" ]; then
  ANDROID_NDK_HOME=$(newest "$ANDROID_HOME/ndk")
fi
[ -n "${ANDROID_NDK_HOME:-}" ] && [ -d "$ANDROID_NDK_HOME/toolchains" ] || need "no Android NDK"
export ANDROID_NDK_HOME
cargo ndk --version >/dev/null 2>&1 || need "cargo-ndk is not installed"
for t in "${RUST_TARGETS[@]}"; do
  rustup target list --installed | grep -qx "$t" || need "the Rust target $t is not installed"
done

# javac: $JAVA_HOME, the PATH, then Android Studio's own JDK.
JAVAC=""
for j in "${JAVA_HOME:+$JAVA_HOME/bin/javac}" "$(command -v javac || true)" "$HOME/.local/opt/android-studio/jbr/bin/javac" \
  /opt/android-studio/jbr/bin/javac /snap/android-studio/current/jbr/bin/javac; do
  if [ -n "$j" ] && [ -x "$j" ]; then JAVAC=$j; break; fi
done
[ -n "$JAVAC" ] || need "no Java compiler (a JDK 17 or newer: set JAVA_HOME, or install Android Studio)"
ANDROID_JAR="$ANDROID_HOME/platforms/$PLATFORM/android.jar"
mapfile -t JAVA_SRC < <(find android/java -name '*.java' | sort)
# compile_java DIR: the activity's classes into DIR; warnings fail it.
compile_java() {
  mkdir -p "$1"
  "$JAVAC" --release 17 -Xlint:all -Werror -encoding UTF-8 -classpath "$ANDROID_JAR" -d "$1" "${JAVA_SRC[@]}"
}

export CARGO_TARGET_DIR="$TAPKVM_CACHE/target-android"
if [ "$LINT" = 1 ]; then
  # Our crate's lints only (cargo caps those of dependencies), as on Linux.
  cargo ndk -t arm64-v8a -P "$API" clippy --locked -p tapkvm-android -- -D warnings
  W=$(mktemp -d); compile_java "$W"; rm -rf "$W"
  echo "ok"; exit 0
fi

# The version: the workspace's (versionName), and as a number Android compares
# (versionCode: 1.2.3 -> 10203; a pre-release 1.2.3-rc.1 shares its release's number
# and is installed over by it only after uninstalling).
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
IFS=. read -r MA MI PA <<<"${VERSION%%[-+]*}"
[ "$MI" -lt 100 ] && [ "$PA" -lt 100 ] || { echo "error: version $VERSION does not fit versionCode (minor and patch below 100)" >&2; exit 1; }
CODE=$((MA * 10000 + MI * 100 + PA))
COMMIT=$(git rev-parse --short=12 HEAD 2>/dev/null || echo none)
[ -z "$(git status --porcelain 2>/dev/null)" ] || COMMIT="$COMMIT.dirty"
echo "==> TapKVM for Android $VERSION (versionCode $CODE), $VARIANT, commit $COMMIT"
echo "    SDK $ANDROID_HOME, build-tools ${BT##*/}, NDK ${ANDROID_NDK_HOME##*/}"

# The dev build (D162): sample boxes for trying the screens, under its own app id
# and name so it installs beside the released app.
FEATURES=() FEATURE_LIST="" MANIFEST=android/AndroidManifest.xml PKG_ARGS=()
W="$CARGO_TARGET_DIR/apk"; rm -rf "$W"; mkdir -p "$W/lib"
if [ "$VARIANT" = dev ]; then
  FEATURES=(--features samples) FEATURE_LIST=samples
  MANIFEST="$W/AndroidManifest.xml"
  sed 's/android:label="TapKVM"/android:label="TapKVM dev"/' android/AndroidManifest.xml > "$MANIFEST"
  grep -q 'android:label="TapKVM dev"' "$MANIFEST" || { echo "error: the manifest has no android:label=\"TapKVM\" to rename" >&2; exit 1; }
  PKG_ARGS=(--rename-manifest-package org.tapkvm.android.dev)
fi
NDK_ARGS=(); for a in "${ABIS[@]}"; do NDK_ARGS+=(-t "$a"); done
# --link-libcxx-shared: openh264 is C++ and needs libc++_shared.so beside the app's library.
cargo ndk --link-libcxx-shared "${NDK_ARGS[@]}" -P "$API" -o "$W/lib" build --locked --release -p tapkvm-android "${FEATURES[@]}"
for a in "${ABIS[@]}"; do [ -f "$W/lib/$a/libtapkvm_android.so" ] || { echo "error: no library for $a" >&2; exit 1; }; done

# The Java activity, as Android's bytecode (classes.dex).
compile_java "$W/classes"
mapfile -t CLASSES < <(find "$W/classes" -name '*.class')
"$BT/d8" --release --min-api "$API" --lib "$ANDROID_JAR" --output "$W" "${CLASSES[@]}"

"$BT/aapt2" compile --dir android/res -o "$W/res.zip"
"$BT/aapt2" link -o "$W/base.apk" --manifest "$MANIFEST" -I "$ANDROID_HOME/platforms/$PLATFORM/android.jar" \
  --version-code "$CODE" --version-name "$VERSION" "${PKG_ARGS[@]}" "$W/res.zip"
(cd "$W" && zip -qr -X base.apk lib classes.dex)
# -P 16: native libraries aligned to 16 KB pages (Android 15 and newer require it).
"$BT/zipalign" -f -P 16 4 "$W/base.apk" "$W/aligned.apk"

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
    keytool -genkeypair -keystore "$KS" -storepass android -keypass android -alias debug -keyalg RSA -keysize 2048 \
      -validity 3650 -dname "CN=TapKVM test key" >/dev/null 2>&1 || { echo "error: keytool (a Java JDK) is needed to make the test key" >&2; exit 1; }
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
