# TapKVM for Android (a preview, D157, D162)

The Android app is in `android/`. It is a Rust crate (`tapkvm-android`) that
runs the egui interface of the client in a touch theme.
`scripts/build-android.sh` packs it into an APK. It needs Android 13 or newer
on 64-bit ARM phones and tablets, or on x86-64 (emulators, Chromebooks).

## What works and what does not work yet

These items work. They are tested on the Android 13 emulator against a real
Pi Zero W box:

- **Pairing by the QR code of the box (D158):** the admin page of the box
  shows the code (`tapkvm://pair?host=…&code=…&fp=…`). The camera app of the
  phone can read it (it opens TapKVM). The scanner in the app can read it, or
  a picture of it (the photo picker or *Share to TapKVM*). You can also paste
  it into *Add a box*. The app pins the certificate from the code before it
  sends the code. The box adds the phone as a device and does not ask for a
  password. The app asks for the camera permission when the scanner opens the
  first time. Without the permission, a picture of the code works.
- **Add a box by address:** the first contact is over TLS. The app shows the
  fingerprint of the certificate, compares it with what the box reports
  (`/api/info`), and pins it on Accept.
- **Sign-in** as an app (`POST /api/login`, `platform: "android"`). The app
  does not keep the password, and it never logs the device token.
- **Boxes are kept (D162):** the app keeps the same fields that the desktop
  keeps in `client.toml`. These are the name, address, pinned certificate,
  device token and tunnel hostname. They are in `boxes.json` in the private
  storage of the app (owner-only, written to a temporary file and renamed).
  Android backup is off. Each box opens with its own fields. When you pair a
  box again, the app updates its fields.
- **Boxes on this network:** the app finds them with mDNS, as the desktop
  clients do (`_tapkvm._tcp.local.`, 3 s every 15 s while the list shows).
  During this time, the activity holds the multicast lock of Android. *Add*
  checks the certificate as for a typed address. If you pull the list down
  from its top, the app looks again and checks the saved boxes again
  immediately.
- **Remote access (D159):** on the network of the box, the stream asks the box
  for its tunnel and saves it with the box. After that, the app can reach the
  box from other places. You can also type the tunnel in under *Edit* on the
  card of the box (with the name and *Remove this box*). The app does not show
  it again after you save it. The tunnel is optional: a box without one works
  on this network as before.
- **Typing (D162):** *Keyboard* opens a typing field above the keys. The text
  goes to the source while you type, with Enter and Backspace. The special
  keys go to the source too (Esc, Tab, arrows, with Ctrl/Alt/Shift/Win held
  for the next key). When the keyboard of the phone is open, the bar folds to
  one row.
- **Fields:** a long press focuses a field. A *Paste* button in the focused
  field reads the Android clipboard (Android shows its own "pasted" notice).
  Password fields have *Show* and *Hide*, and the keyboard always knows they
  are passwords. After *Show* or *Hide*, the keyboard of the phone closes
  (Android then starts its input again). A tap on the field opens the keyboard
  again.
- **Control as on the desktop:** Take control asks the box, and the buttons
  follow its answer (`kvm_state`). If the box refuses an account, the app
  tells the account why. When you leave a box, the app gives back control and
  stops the stream of the box. When a stream stops by itself, the app also
  gives back control, so Back leaves the box. *Send keys*, *Type text…* and
  *Refresh the picture* go to the box.
- **Back (D162):** Android 13 and newer give Back to the app through its back
  callback while something can close or go up. Android 16 sends no Back key
  to apps. On the list with nothing open, Back puts the app away. While you
  control the source, the Escape key of a hardware keyboard goes to the
  source.
- **Over the internet (D159):** pairing takes the tunnel hostname of the box
  from its `/api/info`. The stream asks the box again on its own network. If
  the box does not answer on its own address, the stream uses its tunnel. The
  stream checks the tunnel first: the pinned certificate of the box must
  answer through it. When the address answers again, the stream goes back to
  it in the background. The statistics overlay shows the route.
  Tested on the PC with a stand-in for Cloudflare, but not yet on a phone over
  a real tunnel.
- **The live picture:** the stream WebSocket with H.264 decoded by openh264
  (1280×1024 at 30 fps over 40 s: 2 034 frames in, 2 020 shown), with a
  statistics overlay.
- **The interface** (`android/DESIGN.md`): light and dark themes that follow
  the phone or the choice of the person, with a cross-fade. A drawer (☰).
  A box screen with a top bar, a control bar and a keyboard bar for the keys
  that a phone does not have (Esc, Tab, sticky Ctrl/Alt/Shift/Win, arrows,
  F-keys). The View, Control, Sound and File menus of the desktop as a bottom
  sheet.
- **Messages in place:** a message shows under *Add a box* on the list, or in
  the status chip on the screen of a box. There are no pop-ups.
- **Picture size:** a list of the four sizes (Stretch, Fit, Fill, Actual
  size). Fit is the default. Actual size is the own size of the picture.
- **Landscape while watching:** when you open a box, the screen turns
  sideways. ⋮ › View › *Landscape when watching* turns that off.
- **Full screen:** one floating bar holds every control and scrolls sideways.
  It hides after 4 s and comes back when you tap the picture.
- **Any screen size:** one, two or three card columns by width (compact
  under 600 dp, medium under 840 dp, expanded). A side rail when the screen
  is short and wide. Sheets are at most 640 dp wide. Rotation works live.

These items do not work yet:

- Sound, recording, snapshots, the clipboard, macros, power and Wake-on-LAN,
  the settings of the box and updates from the app. The released app does
  not list them (the dev build shows them with sample answers).
- In control, a tap is a click on the source. There are no gestures yet.
- The app does not yet check the status chip of a box on the list against the
  box.

**Two builds (D162):** the app (`org.tapkvm.android`, "TapKVM") starts with an
empty list. The dev build (`--variant dev`: the `samples` feature,
`org.tapkvm.android.dev`, "TapKVM dev") adds sample boxes. It also adds the
menu entries that are not connected yet, with sample answers, to try the
screens. It installs beside the app. Releases publish both.

## Build

```bash
scripts/build-android.sh --setup     # once: Rust targets, cargo-ndk, the SDK parts, the NDK (a JDK 17+ is yours to install)
scripts/build-all.sh android         # or scripts/build-android.sh
scripts/build-android.sh --lint      # clippy for Android (scripts/check.sh runs it)
```

- **Setup:** `--setup` installs into `~/.cache/tapkvm/android/sdk` and shows
  Google's SDK licences for you to accept. If you already have an SDK, the
  script uses it instead: `ANDROID_HOME` (and `ANDROID_NDK_HOME`). Android Studio can use
  the same SDK folder.
- **Java:** `javac` compiles the activity (`android/java/`). It comes from
  `JAVA_HOME`, the PATH or the JDK of Android Studio. `d8` turns the result
  into `classes.dex`. Its warnings fail the build and `--lint`.
- **Output:** `dist/prod/bin/android/tapkvm-android.apk` (the dev build:
  `dist/dev/...`), with `SHA256SUMS` and `VARIANT` (`features=samples` for the
  dev build). Its version is the workspace's: versionName `1.2.3` becomes
  versionCode `10203`.
- **Signing:** with `TAPKVM_ANDROID_KEYSTORE`, `TAPKVM_ANDROID_KEYSTORE_PASS`
  and `TAPKVM_ANDROID_KEY_ALIAS`, the APK is signed with that release key.
  Without them, it is signed with a local test key (`VARIANT` says
  `signed=test`). Android
  updates an installed app only from an APK signed with the same key.
- **CI:** the job `android` builds and lints the app and keeps the APK as an
  artifact. On a release tag it signs the APK with the project's Android key
  (the secrets `TAPKVM_ANDROID_KEYSTORE_B64` and `TAPKVM_ANDROID_KEYSTORE_PASS`).
  Without these secrets, the tag fails. It checks the app id and name of both
  APKs. The release publishes them as `tapkvm-android-<version>.apk` and
  `tapkvm-android-dev-<version>.apk`, listed in the signed
  `SHA256SUMS-desktop` (D160, D162).

Install on a phone or emulator with `adb install -r dist/prod/bin/android/tapkvm-android.apk`.

## Layout

| Path | What |
|---|---|
| `android/Cargo.toml`, `android/src/lib.rs` | the crate. The entry point is for Android. The rest also builds on a PC for the tests. |
| `android/src/mock.rs` | the screens: list, drawer, box screen, bars, sheets |
| `android/src/live.rs` | a real box: sign-in, stream, decoding |
| `android/src/pairing.rs`, `android/src/scan.rs` | pairing links and pairing. Reading QR codes from camera frames and pictures. |
| `android/src/inbox.rs`, `android/src/jni_sys.rs` | what Android gives the screens (links, frames, Back, night mode). The JNI calls in and out (Android only). |
| `android/src/store.rs`, `android/src/nearby.rs`, `android/src/safe_area.rs` | the kept boxes, the boxes on this network (mDNS), and where the screens can draw |
| `android/java/org/tapkvm/android/TapKvmActivity.java` | the activity: links and shares, the camera permission, Camera2, the photo picker |
| `android/src/*_tests.rs` | their tests (run on a PC) |
| `android/AndroidManifest.xml`, `android/res/` | the manifest, day and night themes, launcher icons |
| `android/DESIGN.md` | colours, type, spacing and motion (Google's DESIGN.md format) |
| `crates/tapkvm-client/src/touch_theme.rs` | the theme and the layout rules, tested on the host |

The launcher icons are rendered from `crates/tapkvm-server/web/logo.svg` by
`cargo xtask icons`, like every other TapKVM icon.

## Found on Android (for the real app)

1. **Keyboard flicker:** egui drops its keyboard request on some frames,
   while a field keeps focus. The winit library then hides and shows the keyboard many times a
   second. The app keeps the request while the same field has focus.
2. **Back with the keyboard open** closes the keyboard first.
3. **The keyboard over fields:** `adjustResize` makes Android shrink the
   content area, and sheets sit on that edge.
4. **Floating areas** get the size of the last frame as their room. The app
   gives sheets their full height, or they never grow.
5. **Missing glyphs:** the built-in font has no arrows, sun and moon or tick.
   The app uses words or drawn icons instead. A test checks that every
   character on the screens has a glyph.
6. **Activity restart hang (fixed, D162):** after some changes (navigation
   mode, a system overlay), Android starts the activity again. Its
   `onDestroy` waits for the Rust thread. The winit loop ignored Destroy, so
   Android reported that the app did not respond. Back then seemed to close
   the app. If Android had destroyed the activity, a reopened app stopped on
   the splash screen. The cause: winit refused a second loop in the same
   process. The vendored `winit` now stops the loop on Destroy and allows a
   new one. The vendored `eframe` no longer looks for the window, which is
   gone by then (`third_party/README.md`). The activity keeps its component
   when it replaces its intent, because without it the restart crashed.
7. **Status bar, night mode and the content area (fixed, D162):** the
   activity reports night mode. The android-activity copy of the
   configuration became old. The activity also reports the system insets. Android 15
   draws edge to edge, and the content rect then covered the status bar.
   `setDark` gives the theme on the screen to the window behind the bars and
   to their icons. This includes a theme chosen in the app.
8. **Launcher icon:** Android puts the plain icon on a white square. An
   adaptive icon fixes that (foreground from the same SVG, background colour
   from `DESIGN.md`).
