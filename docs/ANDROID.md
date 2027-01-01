# TapKVM for Android (D157, D162, D166)

The Android app is in `android/`. Its screens are Kotlin and Jetpack Compose
(Material 3) in `android/app`. A Rust engine
(`crates/tapkvm-mobile`, shared by all mobile apps) does the work behind them. The
`tapkvm-android` crate in `android/src` has only the calls of Android (D166, D231). `scripts/build-android.sh`
builds both into one APK. It needs Android 13 or newer on 64-bit ARM phones
and tablets, or on x86-64 (emulators, Chromebooks).

## What works and what does not work yet

These items work:

- **Pairing by the QR code of the box (D158):** the admin page of the box
  shows the code (`tapkvm://pair?host=…&code=…&fp=…`). The camera app of the
  phone can read it (it opens TapKVM). The scanner in the app can read it, or
  a picture of it (the photo picker or *Share to TapKVM*). The app pins the
  certificate from the code before it sends the code. The box adds the phone
  as a device and does not ask for a password. The app asks for the camera
  permission when the scanner opens the first time. Without the permission, a
  picture of the code works, and *Open settings* opens the settings page of
  the app. The camera picture keeps its shape and is upright in each
  orientation. The camera closes when the app goes to the background.
- **Add a box by address:** the first contact is over TLS. The app shows the
  fingerprint of the certificate, compares it with what the box reports
  (`/api/info`), and pins it on Accept. If the two are different, Accept is
  off. The first contact goes only to private addresses, as on the desktop
  ([CLIENT.md](CLIENT.md#first-contact-private-addresses-only)).
- **Sign-in** as an app (`POST /api/login`, `platform: "android"`). The app
  does not keep the password, and it never logs the device token. If you
  remove the box while its sign-in runs, the app does not keep the sign-in and
  tells the box to end it.
- **Sign-in with a pairing code (D232):** the first form asks for the 6 digits
  that the admin page shows in *Clients & users*. The sixth digit sends them.
  They go only to the certificate that you accepted. *Use a password* opens the
  form with the name, the password and the authenticator code.
- **Default box (D232):** *Open at start* in the menu of a box, or *Settings*,
  *Default box*. The box opens in full screen when the app starts. The app only
  shows it. Tap *Take control* to use its keyboard and mouse. The app knows the
  box by its certificate, so a new address changes nothing.
- **Start after boot (D232):** a switch in *Settings*. TapKVM opens after the
  device starts and you unlock it. Android asks you to allow *Display over other
  apps*, because an app can open its window from the background only with it.
- **Kiosk mode (D232):** a switch in *Settings* for a tablet that only shows a
  box. Android asks you to make TapKVM the Home app. Then the app opens after a
  boot and with the Home button. To stop it, turn the switch off.
  - If the stream ends, the app opens it again after 30 seconds.
  - Updates install between 3 and 5 in the night, but not during a recording.
  - Set the screen lock of Android to *None*. If not, someone must unlock the
    device after each boot.
- **The name of the phone:** the box lists the phone under its model and a
  short mark, for example `Phone 8 (7f3a)`. Each installation makes its own
  mark one time (`device-mark` in the private storage). Thus two phones of one
  user are two devices, and you can revoke one of them. A phone that is signed
  in keeps the name that the box knows until it signs in again. The old entry
  then stays on the list of the box until you revoke it.
- **Boxes are kept (D162):** the app keeps the same fields that the desktop
  keeps in `client.toml`. These are the name, address, pinned certificate,
  device token and tunnel hostname. They are in `boxes.json` in the private
  storage of the app (owner-only, written to a temporary file and renamed).
  The device token is sealed (AES-GCM) with a key in the Android Keystore,
  which never leaves it. Boxes saved by the 1.1.0 app stay and still open.
- **No backup (D166):** `allowBackup` is off, and data extraction rules
  exclude every file. A token sealed on one phone cannot open on another.
- **Nearby devices on Android 17 (D167):** Android 17 blocks the local
  network for apps that target it until the user allows *Nearby devices*.
  The page of the first start asks for it. While the permission is off, the list
  shows a card with *Allow*, and an error for a box on this network says why.
  If Android shows no question, *Allow* opens the settings page of the app.
  Boxes reached through the internet work without it. Android 16 and older
  give the access without a question.
- **Wi-Fi with mobile data as the main network (D167):** Samsung's *Switch
  to mobile data* can make mobile data the main network while Wi-Fi stays
  connected. Then the connections of the app do not reach the boxes on the
  Wi-Fi. While this is so, the app uses the Wi-Fi. It does not go around a
  VPN. *Settings, Diagnostics* shows which network the app uses.
- **Boxes on this network:** the app finds them with mDNS, as the desktop
  clients do (`_tapkvm._tcp.local.`). During this time, the activity holds the
  multicast lock of Android. *Add* checks the certificate as for a typed
  address. Pull the list down to look again and to check the saved boxes
  again immediately. The app also asks each box for an answer to itself, because some
  systems, for example FydeOS, drop the answers to the whole network (D250).
- **A box with a new address (D192):** sometimes a saved box does not
  answer at its address. The app then looks for its certificate on the network. It also tries the
  other private addresses that the box told it. It uses a new address only if
  the pinned certificate answers there. Then it saves the address. The name,
  the sign-in and the tunnel stay. A box saved by a hostname that no longer
  exists is found in the same way (D193).
- **Status on the list:** the engine checks each saved box every 20 s while
  the list shows. It tries the address with the pinned certificate, then a new
  address of the box, then the tunnel. Each check makes a new connection through the tunnel. A coloured dot
  and a word show the result.
- **Sign in again:** if a box refuses the saved sign-in, open the menu of its
  card and select *Sign in again*. The certificate and the name stay.
- **Remote access (D159):** on the network of the box, the stream asks the box
  for its tunnel and saves it with the box. After that, the app can reach the
  box from other places. If the box says that it has no tunnel, the app
  removes the saved one. You can also type the tunnel in under *Edit* on the
  menu of the box card. The app does not show it again after you save it. The
  tunnel is optional: a box without one works on this network as before.
- **The admin page (D185):** *Admin page* in the menu of a box opens its
  options. They are the button *Open admin page* and the switch *Admin page
  over the internet*. The page opens in the app. The account must have the right to use
  it. The app asks the box for these options when you open them. Away from
  home, the box asks for the authenticator code or the password. Android asks
  where to save a file that you download from the page. The app shows only the
  page of the box there, and keeps nothing of it. The page needs Android
  System WebView 111 or newer, which Google Play updates.
- **Over the internet (D159):** pairing takes the tunnel hostname of the box
  from its `/api/info`. If the box does not answer on its own address, the
  stream uses its tunnel. The stream checks the tunnel first: the pinned
  certificate of the box must answer through it. When the address answers
  again, the stream goes back to it in the background. The viewer bar shows
  the route. If the tunnel leads to a box with another certificate, the stream
  ends and says so. That box gets no sign-in. The list then shows *Its tunnel
  leads to another box* in place of *Offline*, because the box itself can be on.
- **Add a box over the internet (D176):** scan the pairing code on the admin
  page of the box. While remote access is on, the code also names the tunnel
  of the box. When the box does not answer on its own address, the app pairs
  through the tunnel, with the certificate from the code pinned. Cloudflare
  cannot read the code or take the place of the box. An internet name typed
  under *Add* is refused, and the app tells you to scan the pairing code.
- **A trusted certificate stays (D177):** a pairing code or *Add* for a box on
  the list with another certificate is refused. To trust a new certificate,
  remove the box first.
- **A pairing that you leave:** the box can be slow, and you can close the
  pairing sheet. The app then does not add the box and keeps no sign-in. If the
  box answers, the app ends the new sign-in on the box. It tells you that the
  phone can be on the list of devices of the box.
- **The live picture (D215):** the stream WebSocket with H.264. OpenH264
  decodes it in software, and the engine copies each picture into the surface of
  the viewer. With *Hardware*, the video hardware of the phone decodes it
  (MediaCodec) and puts the pictures straight on the surface.
  - The app tells the box the largest picture that its decoder can play
    (`decoder_info`). It says this after the sign-in, and again after a change.
  - If the decoder refuses the setup, the app asks again with fewer values, up to
    three times (D265).
  - If a device has more than one video hardware, each one gets its turn (D265).
  - If the hardware shows no picture on the surface, the app takes the pictures
    from its memory (D249).
  - OpenH264 takes over when the hardware gives an error, gives no picture for
    1 second on both ways, or gives a wrong size. All ways together have about
    5 seconds (D263). It also takes over when the hardware
    keeps two or more pictures back for 3 seconds. This occurs only for a stream
    that software can play: up to 1080p30, or 720p60. The app says this one time.
  - The app does not wait for the video hardware. A decoder that does not open
    in 1 second counts as an error. When Android takes the surface away, the app
    waits at most half a second for the decoder.
  - *Video decoding* is in Settings and in the *More* menu of the viewer.
    *Automatic* is software on Android (`AUTOMATIC_USES_HARDWARE` in
    `crates/tapkvm-mobile/src/decoder.rs`). *Hardware* uses the hardware, and *Software* does
    not. It takes effect at once, and the app keeps the choice. After a fault of
    the hardware, a new choice tries it again.
    The line *In use now* shows what decodes, and why.
  - *Statistics* shows the decoder, its time for a picture, how many
    pictures wait in it, and the size of the picture.
  - The colours follow the data in the stream (BT.601 or BT.709, limited or full
    range). A stream without this data is BT.601. The desktop client uses the
    same code (`tapkvm-proto`).
- **Control as on the desktop:** *Take control* asks the box, and the dock
  follows its answer (`kvm_state`). If the box refuses an account, the app
  tells the account why. When you leave a box, the app gives back control and stops the
  stream. When a stream stops by itself, the app also gives back control.
- **The fingers as the mouse (D229),** in control. *More*, *Gestures* shows this list:
  - Tap: click. Double tap: double click.
  - Long press, or a tap with two fingers: right click.
  - Tap with three fingers: middle click.
  - Two fingers up or down: the wheel.
  - One finger that moves: drag.
  - With the *Relative* mouse type (for DVRs), the picture is a touchpad. One finger
    moves the pointer. To drag, tap, then touch again and move (D239). A long press
    and then a move is a drag too.
- **The functions of the desktop client (D229)** are in *More*, with the same names:
  *Type the clipboard*, *Macros*, *Mouse type*, *Reset the pointer position*, *Power*
  (*Wake over the network* and *Press the power button*), *Stream quality*, *Connection
  details* and *Reconnect*. The box answers each action, and the app shows the answer.
  The app asks before Ctrl+Alt+Del, the power button and a change of the mouse type.
- **Typing (D162, D166, D177):** the keyboard button opens a bar with special
  keys (Esc, Enter, Tab, Backspace, arrows, Del, F1, F2, F5, F12) and sticky Ctrl, Alt, Shift
  and Win, and the phone keyboard. Above the keys is a typing field. When the phone keyboard
  leaves little room, the field and the keys are in one row. Type the text, then
  select *Send* (D235). With an empty field, *Send* on the phone keyboard is Enter.
  Without control, the field keeps the text. The phone keyboard
  learns nothing from this field. Without control, the app says "Take control
  first." *More keys* sends Ctrl+Alt+Del and other combinations.
  *Type text* sends a longer text key by key.
- **Text fields (D166):** all fields are Android's own. Any keyboard works,
  Gboard first. A long press shows Android's Cut, Copy and Paste menu. The
  keyboard stays open when you move between fields. Passwords and the
  internet address use Android's secure field with an eye button. The
  keyboard learns nothing from it, and its text cannot be copied out.
- **Back (D162):** Back closes a sheet, leaves full screen, leaves the viewer
  or Settings, in that order. From the code or password for the admin page it
  goes to the options of the box. From *About* and *Diagnostics* it goes to Settings. On the list with nothing open, Back puts the app
  away. Android 13 and newer give Back to the app through its back callback.
- **The interface** (`android/DESIGN.md`): see the design document for the
  list, the viewer, the sheets and Settings. Light and dark themes follow the
  phone, or the choice in Settings (Auto, Light, Dark).
- **Messages in place:** a short message shows at the bottom of the screen
  (a snackbar), or in the sheet that is open. There are no pop-ups.
- **Picture size:** four sizes (Stretch to window, Fit to window, Fill window,
  Actual size). Stretch is the default, as in the other clients. Each box keeps its
  own choice.
- **Sound (D226):** the app plays the sound of the box on the speaker or the
  headphones, as Android selects. *More*, *Sound* has the volume and *Mute*. Each
  box keeps its own values. In landscape and in full screen, a speaker button
  mutes the box. The volume keys of the phone change the volume of all apps.
  - While the box sends no sound, the app says it, and the volume and *Mute* do not work.
  - A call pauses the sound. The sound comes back after the call.
  - If another app starts to play, or if you pull out the headphones, the app
    mutes the box and says why. Your choice for the box does not change.
  - The app stops the music of the phone only when the box sends sound.
- **Share diagnostics (D259, D263):** *More*, *Share diagnostics*. Each box has its own switch, and it is off by default. If you
  turn it on, an admin of the box can see the version of the app, the system, the model and the chip. They also see what
  decodes the video, and why. The app also sends numbers about the stream, and no picture (D262). The box keeps the last 10
  connections for 30 days. It deletes them when you turn the switch off.
- **A real keyboard and mouse (D233):** in control, the mouse moves the pointer
  of the source, with its five buttons and its wheel. The keys go to the source
  by their places, so the keyboard layout of the source applies. A held key stays
  down.
  - Ctrl+Alt+C takes control. Ctrl+Alt+R gives it back.
  - The media keys go to the source too. The keys for volume, Back and Home stay with Android.
  - In full screen, move the mouse to the lower edge to show the controls.
- **Chromebooks and computers with Android apps, such as FydeOS (D236):** the
  app runs in a window of any size and in full screen. The mouse, the touchpad
  and the keyboard work as on a computer. The app needs no camera and no
  touchscreen. The APK has the code for 64-bit Intel, AMD and ARM processors.
  - With the relative mouse type, click the picture to give the mouse to the
    source. Ctrl+Alt+R gives it back. Ctrl+Alt+M frees the mouse, and control stays.
  - If you use the device over VNC or another remote desktop, turn off *Capture the mouse*
    in *More*, *Mouse type* (D255). Your pointer stays free, and the pointer of
    the source goes to its place. If the two pointers drift apart, select *Reset the pointer position*.
  - On a touchpad, two fingers turn the wheel, and a tap with two fingers is a
    right click (D239). To drag, press the touchpad and move (D264).
  - Kiosk mode needs a system with a Home app that can change. If the system
    has none, the app says so.
- **Wrong colours (D244):** some video hardware reports no error and shows a
  picture that is green and magenta. In the first seconds of a stream, the app
  compares the colours on the screen with the stream.
  - If they are wrong, the app takes the pictures from the decoder itself and draws
    them. The video hardware still decodes. The app remembers this for the device.
  - If they stay wrong, the app changes to *Software* and says so.
- **Full screen (D177):** the full screen button hides the bars of the app and the
  system bars. A double tap on the picture does the same while you watch. A tap shows a
  floating bar with *Take control* or *Release*, *Statistics*, *Mute*, *Exit full
  screen* and *More*. In control, it also has the keys. It hides after 4 seconds. A
  swipe from the edge shows the system bars for a short time. *Exit full
  screen* or Back leaves it. So does a double tap while you watch.
- **Screen on:** while a stream is open, the screen of the phone stays on. It
  can go off again when the stream stops or you leave the viewer.
- **Lost connection:** if no data comes from the box for 20 s, the app connects
  again. It also tries again when the box is at its viewer limit. While there
  is no live picture, the state shows over the picture, also in full screen.
  If the source gives no signal, the state is *No HDMI signal*.
- **Restart of the box (D198):** after system updates, the box can need a restart.
  A card over the top of the picture shows the time that is left and the reason.
  You can continue to work. *Postpone* asks the box to restart later, and shows
  only if your account may do this. If a low screen has no room for the card
  beside the keys, the top bar shows the time. When the box restarts, the app
  connects again.
- **In the background (D177):** when the app goes to the background, it gives
  back control and stops the stream. It opens the stream again when you come
  back. Recents shows no picture of the viewer, the sign-in or the admin page.
- **Updates (D171):** the app checks GitHub for a new release when you open
  it, at most once a day. If the check fails, the app tries again when you
  open it one hour later or more. Settings, *Updates* has
  *Check for updates* and the switch *Install updates automatically* (on by
  default).
  - The app downloads the APK, checks it against the signed checksum list of
    the release, and gives it to the installer of Android. The install waits
    while a box or a form is open.
  - Android closes the app while it installs, then a notification opens the
    new version. The first time, Android asks you to confirm the update.
  - Android installs an update only if you allow installs from TapKVM (D243).
    *Install updates* on the permissions page opens the switch of Android. If the
    switch is off when you select *Check for updates*, the app opens the same page.
    The update continues when you come back.
  - The daily check runs also with the switch off. The app then only tells you
    about a new version. It does the same while Android does not allow
    installs from TapKVM, and it tells you where to allow them. *Check for updates* installs the version.
  - If you did not answer for notifications before, the app asks one time. It asks
    when you select *Check for updates*, or before it installs an update. If Android must ask you to
    confirm while the app is in the background, a notification opens the
    question.
- **Snapshots and recording (D227):** *More*, *Save snapshot* saves the
  picture of the box to `Pictures/TapKVM` (PNG). *More*, *Start recording* saves
  picture and sound to `Movies/TapKVM` (`.mkv`). Where the box sends no sound, the
  file has silence (D230).
  - Full screen has a button for each in its bar.
  - The time of the recording shows over the picture. *More*, *Stop recording*
    ends it.
  - A recording also ends when you leave the box or the app. The app keeps it.
  - The gallery and other video players of the phone show the files. The app
    needs no permission for this.
- **Permissions (D228):** at the first start, a page shows what the app asks
  Android for, with the reason and *Allow*. *Continue* closes the page, also
  when you allow nothing.
  - *Install updates* and *Notifications* are on the page, and *Nearby devices* on Android 17.
  - The scanner asks for the camera when you open it the first time.
  - Later starts do not ask again. *Settings*, *Permissions* shows each permission
    and has *Allow*. If Android shows no question, the settings page of Android opens.
  - Snapshots and recordings need no permission on Android 13 to 17. The app can
    add its own files. It cannot see your other photos and videos.
- **Any screen size:** the list is one column on a phone held upright. It
  becomes a grid on wider windows (cards at least 270 dp wide). In landscape,
  the top bar of the viewer floats over the picture. The viewer is always landscape, also
  with the rotation lock on (D169). The list and Settings turn with the phone.
- **Messages over the picture:** a connection message is in the middle of the
  picture. A long message wraps, and scrolls if it does not fit.
- **About:** Settings, *About* shows the version, the licence, the video
  decoder and the security. It has links to the project page and to the
  open-source notices.
- **Diagnostics:** Settings, *Diagnostics* opens a page that shows what runs on
  the phone, for a fault report, with no addresses. *Copy* puts it on the clipboard.

**Two builds (D162):** the app (`org.tapkvm.android`, "TapKVM") starts with an
empty list. The dev build (`--variant dev`: the `samples` feature,
`org.tapkvm.android.dev`, "TapKVM dev") adds sample boxes to try the screens.
The sample boxes have no stream. The dev build installs beside the app.
Releases publish only the app. Build the dev build yourself (D181).

## Build

```bash
scripts/build-android.sh --setup      # once: Rust targets, cargo-ndk, the SDK parts, the NDK, Gradle's files (a JDK 17+ is yours to install)
scripts/build-all.sh android          # or scripts/build-android.sh
scripts/build-android.sh --variant dev
scripts/build-android.sh --lint       # clippy for Android and the app's JVM tests (scripts/check.sh runs it)
scripts/build-android.sh --ui-tests   # the Compose screen tests on a running emulator or phone
```

The script runs cargo-ndk for the engine, then Gradle offline for the app,
then apksigner.

- **Setup:** `--setup` installs into `~/.cache/tapkvm/android/sdk` and shows
  Google's SDK licences for you to accept. It also downloads Gradle's files
  into `$TAPKVM_CACHE/gradle`. If you already have an SDK, the script uses it
  instead: `ANDROID_HOME` (and `ANDROID_NDK_HOME`). Android Studio can use the
  same SDK folder and open `android/` as a Gradle project.
- **Needs:** a JDK 17 or newer (`JAVA_HOME`, the PATH or the JDK of Android
  Studio), compileSdk 37.2 and build-tools 37.0.0.
- **Gradle:** the wrapper is pinned by SHA-256.
  `android/gradle/verification-metadata.xml` holds the SHA-256 of each file
  that Gradle uses, so Gradle refuses any other file. The versions are in
  `android/gradle/libs.versions.toml`. R8 shrinks the app and keeps the JNI
  names.
- **Work files:** in `$TAPKVM_CACHE/android-build` (D105), not in the source
  tree.
- **Output:** `dist/prod/bin/android/tapkvm-android.apk` (the dev build:
  `dist/dev/...`), with `SHA256SUMS` and `VARIANT` (`features=samples` for the
  dev build). Its version is in `android/Cargo.toml`, equal to the desktop client's: versionName `1.2.3` becomes
  versionCode `10203`.
- **Signing:** with `TAPKVM_ANDROID_KEYSTORE`, `TAPKVM_ANDROID_KEYSTORE_PASS`
  and `TAPKVM_ANDROID_KEY_ALIAS`, the APK is signed with that release key.
  Without them, it is signed with a local test key (`VARIANT` says
  `signed=test`). Android updates an installed app only from an APK signed
  with the same key.
- **CI:** the job `android` runs `--lint`, then builds the APK and keeps
  it as an artifact. On a release tag it signs the APK with the project's
  Android key (the secrets `TAPKVM_ANDROID_KEYSTORE_B64` and
  `TAPKVM_ANDROID_KEYSTORE_PASS`). Without these secrets, the tag fails. It
  checks the app id and name of the APK. The release publishes it as
  `tapkvm-android-<version>.apk`, listed in the signed `SHA256SUMS-desktop`
  (D160). GitHub does not build the dev build: it is for local tests only (D181).

Install on a phone or emulator with `adb install -r dist/prod/bin/android/tapkvm-android.apk`.

## Tests

- **Rust** (on a PC, `cargo test -p tapkvm-mobile`): `admin_page_tests.rs`, `engine_tests.rs`,
  `live_tests.rs`, `decoder_tests.rs`, `surface_tests.rs`, `pairing_tests.rs`,
  `scan_tests.rs`, `sound_tests.rs`, `update_tests.rs`, and the tests in `keys.rs`, `lib.rs`, `status.rs`, `store.rs` and
  `window.rs`.
- **Kotlin on the JVM** (`--lint`): the tests in `android/app/src/test`, for
  example `AdminPageTest`, `AppModelTest`, `HardKeysTest`, `SoundTest`, `StartTest`, `UpdateModelTest`, `VideoTest` and `ViewerModelTest`. The fake
  engine is in `android/app/src/sharedTest`.
- **On Android** (`--ui-tests`): the tests in `android/src/sound_sys.rs`, with the Opus decoder and the
  sound device of Android. They need a running emulator or phone, as do the Compose screens.
- **Compose screens** (`--ui-tests`): `ScreensTest`, `ScreenSizesTest`,
  `AdminPageScreenTest` and `JsonOnAndroidTest` in `android/app/src/androidTest`. They need a running emulator or phone.

## Layout

| Path | What |
|---|---|
| `android/settings.gradle.kts`, `android/app/build.gradle.kts` | the Gradle project. The versions are in `android/gradle/libs.versions.toml`. |
| `android/app/src/main/kotlin/org/tapkvm/android/` | the app. `TapKvmActivity.kt` (the activity: links, shares, Back, full screen), `AppModel.kt` (the state of the screens), `BoxesScreen.kt`, `Viewer.kt`, `TouchMouse.kt` (the fingers as the mouse), `Sheets.kt`, `SettingsScreen.kt` (also About and Diagnostics), `TopBar.kt` (the one top bar), `AdminPage.kt` (the admin page of a box in a web view), `Scanner.kt` (Camera2 and the photo picker). `Preview.kt` (the shape of the camera picture), `LocalNetwork.kt` (*Nearby devices*), `Permissions.kt` (the page of the permissions), `Gallery.kt` (snapshots and recordings in the gallery), `WifiRoute.kt` (Wi-Fi beside mobile data), `Updater.kt` (the installer of Android and the notifications), `Theme.kt`. `SoundFocus.kt` gives the sound room for calls and other apps. |
| `android/app/src/main/kotlin/org/tapkvm/android/Engine.kt`, `Model.kt` | the calls to the Rust engine and the data that comes back (JSON) |
| `android/app/src/main/kotlin/org/tapkvm/android/KeystoreSealer.kt` | seals the device tokens with a key in the Android Keystore |
| `android/app/src/main/AndroidManifest.xml`, `android/app/src/main/res/` | the manifest, the themes, the launcher icons, the backup rules, the network rules (plain HTTP to this phone only) |
| `android/Cargo.toml`, `android/src/lib.rs` | the engine crate. All but the JNI layer and the window drawing also builds on a PC for the tests. |
| `crates/tapkvm-mobile/src/engine.rs` | what the screens call: saved boxes, first contact, sign-in, pairing, the stream, the keys |
| `crates/tapkvm-mobile/src/admin_page.rs` | the calls for the admin page, and its port on the phone |
| `android/src/jni_sys.rs` | the JNI calls (Android only). The only JNI code. |
| `crates/tapkvm-mobile/src/live.rs` | a real box: sign-in and stream. |
| `crates/tapkvm-mobile/src/decoder.rs`, `window.rs` | the choice of the decoder, the picture in software. The size and the colours in the stream are in `tapkvm-proto` (`h264.rs`, `yuv.rs`). |
| `crates/tapkvm-mobile/src/surface.rs` | the surface and its decoder between the threads, with a limit for each wait. |
| `android/src/codec_sys.rs` | MediaCodec and the surface (Android only). |
| `crates/tapkvm-mobile/src/recording.rs` | the recording of a stream, and its folder in the app. The writer is in `tapkvm-proto` (`record.rs`, `mkv.rs`). |
| `crates/tapkvm-mobile/src/sound.rs` | the sound of a stream: the thread, the volume, when the device opens and closes. The buffer is in `tapkvm-proto` (`audio_out.rs`). |
| `android/src/sound_sys.rs` | the sound device (AAudio) and the Opus decoder (MediaCodec) of Android (Android only). |
| `crates/tapkvm-mobile/src/pairing.rs`, `crates/tapkvm-mobile/src/scan.rs` | pairing links and pairing. Reading QR codes from camera frames and pictures. |
| `crates/tapkvm-mobile/src/store.rs`, `crates/tapkvm-mobile/src/nearby.rs`, `crates/tapkvm-mobile/src/status.rs`, `crates/tapkvm-mobile/src/keys.rs` | the kept boxes, the boxes on this network (mDNS), whether each box answers, keys and text for the box |
| `crates/tapkvm-mobile/src/update.rs` | finds, downloads and checks a new release (D171) |
| `android/src/*_tests.rs` | their tests (run on a PC) |
| `android/DESIGN.md` | colours, type, spacing and motion (Google's DESIGN.md format) |
| `crates/tapkvm-client/src/touch_theme.rs` | the colours, tested for contrast on the host. `Theme.kt` uses the same values. |

The launcher icons are rendered from `portal/public/logo.svg` by
`cargo xtask icons`, like every other TapKVM icon.

## Found on Android

These items were found while the app used egui in a NativeActivity (D157,
D162). The native app (D166) resolves the items about text fields.

1. **Text fields in a NativeActivity (resolved, D166):** Android's text
   features did not reach egui. These are the input connection, the selection
   handles, the Cut/Copy/Paste menu, autofill and the clipboard of the
   keyboard. Each one made by hand broke again. The keyboard closed and opened
   on each tap of a field. Compose text fields have all of it.
2. **Back with the keyboard open** closes the keyboard first.
3. **The keyboard over fields:** `adjustResize` makes Android shrink the
   content area. The viewer adds the keyboard height under its bars, so the
   typing field stays above the keyboard.
4. **Activity restart:** after some changes (navigation mode, a system
   overlay), Android can start the activity again. The activity declares these
   changes in `configChanges`, so Compose handles them without a restart. The
   activity keeps its name (`TapKvmActivity`), so home screen shortcuts stay.
5. **Edge to edge:** Android 15 and newer draw edge to edge. Each screen keeps
   its content clear of the status bar, the navigation bar and the display
   cut-out. Only the picture goes under them, in landscape and in full screen.
6. **Local network on Android 17 (D167):** a phone with Android 17 found no
   boxes, and its connections timed out. A phone with an older Android
   worked. Android 17 enforces the local network permission
   (`ACCESS_LOCAL_NETWORK`, in *Nearby devices*) for apps that target it.
7. **Launcher icon:** Android puts the plain icon on a white square. An
   adaptive icon fixes that (foreground from the same SVG, background colour
   from `DESIGN.md`).
8. **One surface, one kind of decoder (D215):** a surface that the engine drew
   on does not accept MediaCodec. The engine then asks for a new surface
   (`surface` in its state), and `Viewer.kt` makes the `SurfaceView` again.
9. **Pictures kept back (D215):** Android's own software decoder kept five
   pictures back for a stream of `nvh264enc`. This encoder does not say that
   all pictures are in order. The engine adds this to the stream for MediaCodec
   (`h264.rs` in `tapkvm-proto`). In the emulator, this decoder then kept two
   pictures back. That is still too late, so OpenH264 takes over.
