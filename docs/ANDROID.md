# TapKVM for Android (a preview, D157)

The Android app lives in `android/`: a Rust crate (`tapkvm-android`) that runs
the client's egui interface in a touch theme, packed into an APK by
`scripts/build-android.sh`. Android 13 or newer; 64-bit ARM phones and tablets,
and x86-64 (emulators, Chromebooks).

## What works and what doesn't yet

Works, tested on the Android 13 emulator against a real Pi Zero W box:

- **Pairing by the box's QR code (D158):** the code on the box's admin page
  (`tapkvm://pair?host=…&code=…&fp=…`) is read by the phone's camera app (it
  opens TapKVM), by the scanner in the app, from a picture (the photo picker
  or *Share to TapKVM*), or pasted into *Add a box*. The certificate is pinned
  from the code before the code is sent; the box adds the phone as a device and
  no password is asked for. The camera permission is asked for when the scanner
  first opens; without it a picture of the code works.
- **Adding a box by address:** first contact over TLS, the certificate's
  fingerprint shown and compared with what the box reports (`/api/info`), and
  pinned on Accept.
- **Sign-in** as an app (`POST /api/login`, `platform: "android"`). The
  password is not kept; the device token is held in memory only, never logged.
- **Control as on the desktop:** Take control asks the box, and the buttons
  follow its answer (`kvm_state`); an account the box refuses is told why.
  Leaving a box gives control back and ends its stream.
- **Over the internet (D159):** pairing takes the box's tunnel hostname from its `/api/info`; the stream asks the box again on its own network. When the box does not answer on its own address, the stream goes through its tunnel (checked first: the box's pinned certificate must answer through it) and moves back in the background when the address answers again; the statistics overlay names the route. Tested on the PC with a stand-in for Cloudflare; not yet on a phone over a real tunnel.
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
- no sound, recording, network discovery or updates yet;
- in control a tap is a click on the source, but there are no gestures and the keys are not sent yet;
- the bugs listed below that need a Kotlin shell or a fix in android-activity.

## Tests

The app's screens and stream also build on a PC, so `cargo test -p tapkvm-android`
(and with it `cargo test --workspace`, `scripts/check.sh` and CI) runs them;
only the entry point, the phone's settings and JNI are Android's (lib.rs).

- `android/src/live_tests.rs`: the stream's protocol without a network, and end
  to end against the desktop client's stand-in box
  (`crates/tapkvm-client/src/tests/fake_server.rs`): sign-in, the password sent
  only over the pinned certificate, a real H.264 picture decoded, a broken one
  answered with a keyframe request, the box's reason when it ends the stream.
- `android/src/mock_tests.rs`: the screens drawn without a phone at 360×640 to
  1280×800 dp, light and dark, tapped by their labels (as the desktop's
  `ui_tests.rs`): nothing cut off or out of reach, Back's order, landscape
  while watching, the full-screen bar, sticky keys, control following the box,
  adding a box against the stand-in box, every entry of More and the drawer.
- `android/src/pairing_tests.rs`, `scan_tests.rs`: pairing links read or
  refused with the reason, pairing against the stand-in box (the code goes only
  to the pinned certificate), and QR codes read from screens, turned camera
  frames with padded rows, colour pictures and large photos. The scanner and
  pairing sheets are in `mock_tests.rs`: links pasted and opened, the camera on
  only while the scanner is open, the permission refused, pictures.

They found and fixed (2026-12-19): addresses with `https://`, a port in
brackets or a bare IPv6 address were misread; pictures after a lost packet were
decoded against a missing one (smeared) and no keyframe was asked for; the frame
rate stayed at its last value when pictures stopped; Ctrl, Alt, Shift and Win
never stayed on; Take control showed "You control" for an account the box
refuses, and Back could take control again on the way out; leaving a box kept
control and its stream; a tap on the picture held sideways was no click;
the drawer's lower entries were out of reach on a phone held sideways; the
password stayed in memory after *Later*; a box reporting another fingerprint
could be accepted; Escape on a hardware keyboard closed the sheet with the keyboard.

## Building

```bash
scripts/build-android.sh --setup     # once: Rust targets, cargo-ndk, the SDK parts, the NDK (a JDK 17+ is yours to install)
scripts/build-all.sh android         # or scripts/build-android.sh
scripts/build-android.sh --lint      # clippy for Android (scripts/check.sh runs it)
```

- **Setup:** `--setup` installs into `~/.cache/tapkvm/android/sdk` and shows
  Google's SDK licences for you to accept. An SDK you already have is used
  instead: `ANDROID_HOME` (and `ANDROID_NDK_HOME`). Android Studio can use
  the same SDK folder.
- **Java:** the activity (`android/java/`) is compiled with `javac` from
  `JAVA_HOME`, the PATH or Android Studio's own JDK, and turned into
  `classes.dex` by `d8`; its warnings fail the build and `--lint`.
- **Output:** `dist/prod/bin/android/tapkvm-android.apk`, with `SHA256SUMS`
  and `VARIANT`. Its version is the workspace's: versionName `1.0.17`,
  versionCode `10017`.
- **Signing:** with `TAPKVM_ANDROID_KEYSTORE`, `TAPKVM_ANDROID_KEYSTORE_PASS`
  and `TAPKVM_ANDROID_KEY_ALIAS` the APK is signed with that release key;
  otherwise with a local test key (`VARIANT` says `signed=test`). Android
  updates an installed app only from an APK signed with the same key.
- **CI:** the job `android` builds and lints the app and keeps the APK as an
  artifact. On a release tag it signs the APK with the project's Android key
  (the secrets `TAPKVM_ANDROID_KEYSTORE_B64` and `TAPKVM_ANDROID_KEYSTORE_PASS`;
  without them the tag fails) and the release publishes it as
  `tapkvm-android-<version>.apk`, listed in the signed `SHA256SUMS-desktop`
  (D160).

Install on a phone or emulator with `adb install -r dist/prod/bin/android/tapkvm-android.apk`.

## Layout

| Path | What |
|---|---|
| `android/Cargo.toml`, `android/src/lib.rs` | the crate; the entry point is Android's, the rest also builds on a PC for the tests |
| `android/src/mock.rs` | the screens: list, drawer, box screen, bars, sheets |
| `android/src/live.rs` | a real box: sign-in, stream, decoding |
| `android/src/pairing.rs`, `android/src/scan.rs` | pairing links and pairing; reading QR codes from camera frames and pictures |
| `android/src/inbox.rs`, `android/src/jni_sys.rs` | what Android hands the screens; the JNI calls in and out (Android only) |
| `android/java/org/tapkvm/android/TapKvmActivity.java` | the activity: links and shares, the camera permission, Camera2, the photo picker |
| `android/src/*_tests.rs` | their tests (run on a PC) |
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
