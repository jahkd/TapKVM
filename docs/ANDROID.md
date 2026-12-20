# TapKVM for Android (a preview, D157, D162)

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
  password is not kept; the device token is never logged.
- **Boxes are kept (D162):** name, address, pinned certificate, device token
  and tunnel hostname, the fields the desktop keeps in `client.toml`, in
  `boxes.json` in the app's private storage (owner-only, written to a
  temporary file and renamed; Android backup is off). Each box opens with its
  own; pairing a box again updates it.
- **Boxes on this network:** found with mDNS like the desktop clients
  (`_tapkvm._tcp.local.`, 3 s every 15 s while the list shows; the activity
  holds Android's multicast lock meanwhile). *Add* checks the certificate as
  for a typed address. Pulling the list down from its top looks again and
  re-checks the saved boxes at once.
- **Remote access (D159):** on the box's own network the stream asks the box
  for its tunnel and saves it with the box, so the app reaches the box from
  elsewhere after that. It can also be typed in under *Edit* on the box's card
  (with the name and *Remove this box*); it is never shown again once saved.
  Optional: a box without one works on this network as before.
- **Typing (D162):** *Keyboard* opens a typing field above the keys; what is
  typed goes to the source as it is typed, with Enter and Backspace, and the
  special keys (Esc, Tab, arrows, with Ctrl/Alt/Shift/Win held for the next
  key) are sent. With the phone's keyboard up the bar folds to one row. A long
  press focuses a field; a *Paste* button sits inside the focused field and
  reads Android's clipboard (Android shows its own "pasted" notice). Password
  fields have *Show* and *Hide*; the keyboard is told they are passwords either
  way. After *Show* or *Hide* the phone's keyboard closes (Android restarts its
  input then); a tap on the field brings it back.
- **Control as on the desktop:** Take control asks the box, and the buttons
  follow its answer (`kvm_state`); an account the box refuses is told why.
  Leaving a box gives control back and ends its stream; a stream that ends by
  itself gives control up too, so Back leaves the box. *Send keys*, *Type
  text…* and *Refresh the picture* go to the box.
- **Back (D162):** Android 13 and newer hand Back to the app through its back
  callback while something can close or go up (Android 16 sends apps no Back
  key); on the list with nothing open Back puts the app away. A hardware
  keyboard's Escape goes to the source while you control it.
- **Over the internet (D159):** pairing takes the box's tunnel hostname from its `/api/info`; the stream asks the box again on its own network. When the box does not answer on its own address, the stream goes through its tunnel (checked first: the box's pinned certificate must answer through it) and moves back in the background when the address answers again; the statistics overlay names the route. Tested on the PC with a stand-in for Cloudflare; not yet on a phone over a real tunnel.
- **The live picture:** the stream WebSocket with H.264 decoded by openh264
  (1280×1024 at 30 fps over 40 s: 2 034 frames in, 2 020 shown), with a
  statistics overlay.
- **The interface** (`android/DESIGN.md`): light and dark themes that follow
  the phone or the person's choice, with a cross-fade; a drawer (☰); a box
  screen with a top bar, a control bar and a keyboard bar for the keys a phone
  lacks (Esc, Tab, sticky Ctrl/Alt/Shift/Win, arrows, F-keys); the desktop's
  View, Control, Sound and File menus as a bottom sheet.
- **Messages in place:** a message shows under *Add a box* on the list, or in
  the status chip of a box's screen; there are no pop-ups.
- **Picture size:** a list of the four sizes (Stretch, Fit, Fill, Actual
  size), Fit by default; Actual size is the picture's own size.
- **Landscape while watching:** opening a box turns the screen sideways;
  ⋮ › View › *Landscape when watching* turns that off.
- **Full screen:** one floating bar holds every control and scrolls sideways;
  it hides after 4 s and comes back with a tap on the picture.
- **Any screen size:** one, two or three card columns by width (compact
  under 600 dp, medium under 840 dp, expanded), a side rail when the screen
  is short and wide, sheets at most 640 dp wide. Rotation is handled live.

Not yet:

- sound, recording, snapshots, the clipboard, macros, power and Wake-on-LAN,
  the box's settings and updates from the app: the released app does not list
  them (the dev build shows them with sample answers);
- in control a tap is a click on the source; there are no gestures yet;
- a box's status chip on the list is not checked against the box yet.

**Two builds (D162):** the app (`org.tapkvm.android`, "TapKVM") starts with an
empty list. The dev build (`--variant dev`: the `samples` feature,
`org.tapkvm.android.dev`, "TapKVM dev") adds sample boxes and the menu
entries that are not wired yet, with sample answers, for trying the screens;
it installs beside the app. Releases publish both.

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
- **Output:** `dist/prod/bin/android/tapkvm-android.apk` (the dev build:
  `dist/dev/...`), with `SHA256SUMS` and `VARIANT` (`features=samples` for the
  dev build). Its version is the workspace's: versionName `1.2.3` becomes
  versionCode `10203`.
- **Signing:** with `TAPKVM_ANDROID_KEYSTORE`, `TAPKVM_ANDROID_KEYSTORE_PASS`
  and `TAPKVM_ANDROID_KEY_ALIAS` the APK is signed with that release key;
  otherwise with a local test key (`VARIANT` says `signed=test`). Android
  updates an installed app only from an APK signed with the same key.
- **CI:** the job `android` builds and lints the app and keeps the APK as an
  artifact. On a release tag it signs the APK with the project's Android key
  (the secrets `TAPKVM_ANDROID_KEYSTORE_B64` and `TAPKVM_ANDROID_KEYSTORE_PASS`;
  without them the tag fails). It checks both APKs' app id and name, and the
  release publishes them as `tapkvm-android-<version>.apk` and
  `tapkvm-android-dev-<version>.apk`, listed in the signed
  `SHA256SUMS-desktop` (D160, D162).

Install on a phone or emulator with `adb install -r dist/prod/bin/android/tapkvm-android.apk`.

## Layout

| Path | What |
|---|---|
| `android/Cargo.toml`, `android/src/lib.rs` | the crate; the entry point is Android's, the rest also builds on a PC for the tests |
| `android/src/mock.rs` | the screens: list, drawer, box screen, bars, sheets |
| `android/src/live.rs` | a real box: sign-in, stream, decoding |
| `android/src/pairing.rs`, `android/src/scan.rs` | pairing links and pairing; reading QR codes from camera frames and pictures |
| `android/src/inbox.rs`, `android/src/jni_sys.rs` | what Android hands the screens (links, frames, Back, night mode); the JNI calls in and out (Android only) |
| `android/src/store.rs`, `android/src/nearby.rs`, `android/src/safe_area.rs` | the kept boxes; boxes on this network (mDNS); where the screens may draw |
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
5. **Missing glyphs:** the built-in font has no arrows, sun and moon or tick;
   the app uses words or drawn icons, and a test checks every character the
   screens show has a glyph.
6. **Activity restart hang (fixed, D162):** after some changes (navigation
   mode, a system overlay) Android restarts the activity, and its
   `onDestroy` waits for the Rust thread; winit's loop ignored Destroy, so
   Android reported the app as not responding and Back seemed to close it.
   Reopening after Android had destroyed the activity stuck on the splash
   screen, as winit refused a second loop in the same process. The vendored
   `winit` ends the loop on Destroy and allows a new one; the vendored
   `eframe` no longer looks for the window gone by then
   (`third_party/README.md`). The activity keeps its component when it
   replaces its intent, or the restart crashed.
7. **Status bar, night mode and the content area (fixed, D162):** the activity
   reports night mode (android-activity's copy of the configuration went
   stale) and the system insets (Android 15 draws edge to edge, and the
   content rect then covered the status bar); `setDark` gives the window
   behind the bars and their icons the theme on screen, including one chosen
   in the app.
8. **Launcher icon:** Android puts the plain icon on a white square; an
   adaptive icon (foreground from the same SVG, background colour from
   `DESIGN.md`) fixes that.
