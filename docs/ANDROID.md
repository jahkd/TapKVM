# TapKVM for Android (a preview, D157)

The Android app lives in `android/`: a Rust crate (`tapkvm-android`) that runs
the client's egui interface in a touch theme, packed into an APK by
`scripts/build-android.sh`. Android 13 or newer; 64-bit ARM phones and tablets,
and x86-64 (emulators, Chromebooks).

## What works and what doesn't yet

Works, tested on the Android 13 emulator against a real Pi Zero W box:

- **Adding a box by address:** first contact over TLS, the certificate's
  fingerprint shown and compared with what the box reports (`/api/info`), and
  pinned on Accept.
- **Sign-in** as an app (`POST /api/login`, `platform: "android"`). The
  password is not kept; the device token is held in memory only, never logged.
- **The live picture:** the stream WebSocket with H.264 decoded by openh264
  (1280×1024 at 30 fps over 40 s: 2 034 frames in, 2 020 shown), with a
  statistics overlay.
- **The interface** (`android/DESIGN.md`): light and dark themes that follow
  the phone or the person's choice, with a cross-fade; a drawer (☰); a box
  screen with a top bar, a control bar and a keyboard bar for the keys a phone
  lacks (Esc, Tab, sticky Ctrl/Alt/Shift/Win, arrows, F-keys); the desktop's
  View, Control, Sound and File menus as a bottom sheet.
- **Landscape while watching:** opening a box turns the screen sideways;
  ⋮ › View › *Landscape when watching* turns that off.
- **Full screen:** one floating bar holds every control and scrolls sideways;
  it hides after 4 s and comes back with a tap on the picture.
- **Any screen size:** one, two or three card columns by width (compact
  under 600 dp, medium under 840 dp, expanded), a side rail when the screen
  is short and wide, sheets at most 640 dp wide. Rotation is handled live.

Not yet, which is why releases don't publish it:

- the box list starts with sample boxes, and nothing is saved between runs;
- several menu entries only say what they will do (they will call the desktop
  client's own actions);
- no sound, recording, QR pairing, network discovery or updates yet;
- taking control sends clicks to the source, but no gestures or keyboard input;
- the bugs listed below that need a Kotlin shell or a fix in android-activity.

## Building

```bash
scripts/build-android.sh --setup     # once: Rust targets, cargo-ndk, the SDK parts, the NDK
scripts/build-all.sh android         # or scripts/build-android.sh
scripts/build-android.sh --lint      # clippy for Android (scripts/check.sh runs it)
```

- **Setup:** `--setup` installs into `~/.cache/tapkvm/android/sdk` and shows
  Google's SDK licences for you to accept. An SDK you already have is used
  instead: `ANDROID_HOME` (and `ANDROID_NDK_HOME`). Android Studio can use
  the same SDK folder.
- **Output:** `dist/prod/bin/android/tapkvm-android.apk`, with `SHA256SUMS`
  and `VARIANT`. Its version is the workspace's: versionName `1.0.17`,
  versionCode `10017`.
- **Signing:** with `TAPKVM_ANDROID_KEYSTORE`, `TAPKVM_ANDROID_KEYSTORE_PASS`
  and `TAPKVM_ANDROID_KEY_ALIAS` the APK is signed with that release key;
  otherwise with a local test key (`VARIANT` says `signed=test`). Android
  updates an installed app only from an APK signed with the same key.
- **CI:** the job `android` builds and lints the app and keeps the APK as an
  artifact; the release waits for it but does not publish the APK yet.

Install on a phone or emulator with `adb install -r dist/prod/bin/android/tapkvm-android.apk`.

## Layout

| Path | What |
|---|---|
| `android/Cargo.toml`, `android/src/lib.rs` | the crate; built only for Android (empty elsewhere) |
| `android/src/mock.rs` | the screens: list, drawer, box screen, bars, sheets |
| `android/src/live.rs` | a real box: sign-in, stream, decoding |
| `android/AndroidManifest.xml`, `android/res/` | the manifest, day and night themes, launcher icons |
| `android/DESIGN.md` | colours, type, spacing and motion (Google's DESIGN.md format) |
| `crates/tapkvm-client/src/touch_theme.rs` | the theme and the layout rules, tested on the host |

The launcher icons are rendered from `crates/tapkvm-server/web/logo.svg` by
`cargo xtask icons`, like every other TapKVM icon.

## Found on Android (for the real app)

1. **Keyboard flicker:** egui drops its keyboard request on some frames while
   a field keeps focus, and winit then hides and shows the keyboard many times
   a second. The app keeps the request while the same field has focus.
2. **Back with the keyboard open** closes the keyboard first.
3. **The keyboard over fields:** `adjustResize` makes Android shrink the
   content area, and sheets sit on that edge.
4. **Floating areas** get last frame's size as their room; sheets are given
   their full height, or they never grow.
5. **Missing glyphs:** the built-in font has no arrows or sun and moon; the app
   uses words or drawn icons.
6. **Activity restart hang (must fix):** after some configuration changes
   Android restarts the activity, android-activity waits for the Rust thread
   in `onDestroy`, eframe's loop never returns, and Android reports the app as
   not responding. Fix with a Kotlin shell that handles every change itself,
   or a loop that ends on Destroy.
7. **Status-bar icons** follow the theme only through the day and night
   `themes.xml`; a theme chosen in the app needs
   `WindowInsetsController.setSystemBarsAppearance`, on the UI thread (the
   Kotlin shell).
8. **Launcher icon:** Android puts the plain icon on a white square; an
   adaptive icon (foreground from the same SVG, background colour from
   `DESIGN.md`) fixes that.
