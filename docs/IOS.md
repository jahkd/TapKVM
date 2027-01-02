# TapKVM for iPhone and iPad (D231)

One app for iPhone and iPad, for iOS and iPadOS 18 and later. It has the screens, the names and the functions of the [Android app](ANDROID.md). The engine is the same Rust code: `crates/tapkvm-mobile`.

## How to get it

Apple lets a device start only an app with a signature from a developer account. Thus, a TapKVM release on GitHub has no file for iPhone. There are two ways:

- **From Apple:** the owner of a developer account sends the app to TestFlight or the App Store ([below](#sign-it-and-send-it-to-apple)).
- **From the source:** build it in Xcode and start it on your own device ([below](#on-your-own-iphone-or-ipad)). A free Apple account is enough for this.

## What it does

- **Boxes:** the saved boxes with their state, and the boxes on this network. Pull the list down to look again.
- **Add a box:** *Scan code* reads the QR code of the admin page, with the camera or from a photo. The Camera app of iOS can read it too, and opens TapKVM. *Type address* adds a box on your network, after you compare the fingerprint of its certificate.
- **A box with a new address (D192):** the app looks for the certificate of the box on the network, and saves the new address.
- **Away from home (D159, D176):** the app uses the tunnel of the box when its address does not answer. A pairing code with the internet address adds a box from any network ([REMOTE-ACCESS.md](REMOTE-ACCESS.md)).
- **The admin page (D185):** *Admin page* in the menu of a box opens it in the app. The same sheet has the switch *Admin page over the internet*. The app keeps nothing of the page.
- **Viewer:** the picture, and sound with volume and mute for each box. In control, there is the keyboard with special keys, *Type text*, macros and power.
- **Video decoding:** *Automatic* and *Hardware* use the video hardware of the device. If it fails, the app continues in software. *Software* never uses it. The setting is in *Settings* and in *More*.
- **Full screen:** one bar has all the controls, and it hides after a few seconds. Tap the picture to show it again. In control, this tap is also a click. The screen stays on while a stream plays.
- **More:** picture size, stream quality, mouse type, *Statistics*, *Connection details* and *Reconnect*, with the same names as on Android.
- **Fingers as the mouse:** the same rules as on Android. *More*, *Gestures* shows them.
  - Tap: click. Long press, or a tap with two fingers: right click. Tap with three fingers: middle click.
  - Two fingers up or down: the wheel. One finger that moves: drag.
  - With the *Relative* mouse type, the picture is a touchpad. To drag, tap, then touch again and move.
- **Snapshots and recordings** go to Photos. A recording is an MP4 file there, because Photos does not take Matroska files. The app copies the picture as it is and changes the sound from Opus to AAC.
- **Sign-in:** the 6 digits of a pairing code, or a name and a password (D232).
- **Default box (D232):** *Open at start* in the menu of a box, or *Settings*, *Default box*. The box opens in full screen when the app opens. The app only shows it until you tap *Take control*.
- **A real keyboard and mouse (D233):** the rules of the Android app. Ctrl+Alt+C takes control and Ctrl+Alt+R gives it back.
- **Share diagnostics (D259, D263):** *More*, *Share diagnostics*, with one switch for each box, as on Android.
- **Restart of the box (D198):** a card shows the time that is left. *Postpone* shows if your account may do this.
- **In the background:** the app gives back control, ends a recording and stops the stream. It opens the stream again when you come back.
- **Settings:** the default box, the theme (*Auto*, *Light*, *Dark*), video decoding, *Permissions*, *About* and *Diagnostics*. *Diagnostics* has a text for a fault report, without addresses.
- **iPad:** the list has more columns, and the sheets have a limited width. The app runs in a window of any size.

**Different from Android:**

- iOS lets no app start by itself after a boot. To keep an iPad on TapKVM, use *Guided Access* in the iOS settings (*Accessibility*).
- iOS updates the app. The app does not look for updates.
- The viewer turns with the device. On Android, it is always landscape.
- *Automatic* uses the video hardware. On Android, *Automatic* is software.
- **The mouse of an iPad (D274):** with the mouse type *Relative*, click the picture to capture a real mouse. It needs a real keyboard: Ctrl+Alt+M frees the mouse, and Ctrl+Alt+R ends control. iPadOS permits it only if the app fills the screen. In a small window, the pointer stops at the edge.
- iOS has one switch for the local network. When it is off, the list shows a card with a button to the iOS settings.

## Permissions

| Permission | When iOS asks | What it is for |
|---|---|---|
| Local network | After the page at the first start | To find and reach the boxes on your network |
| Camera | When the scanner opens | To scan a pairing code |
| Add to Photos | At the first snapshot or recording | To save them. The app cannot see your other photos and videos |

The token of a box is in a file that the app encrypts with AES-256-GCM. The key is in the Keychain of this device and does not go into a backup or to another device.

## Build

You need a Mac with Apple Silicon, Xcode 26 or later with its iOS part, and Rust ([rustup.rs](https://rustup.rs)). The build does not work on Linux or Windows, because Apple gives its SDK only for macOS.

```bash
scripts/build-ios.sh --check         # builds nothing, and says what is missing
scripts/build-ios.sh --test          # the tests on one iPhone and one iPad in the simulator
scripts/build-ios.sh                 # the app for devices, without a signature
```

`--test` takes the names of other simulators too, for example `--test "iPhone 17"`.

The output is `~/.cache/tapkvm/ios-build/TapKVM.xcarchive`. GitHub runs the last two commands for each client release, in the job of the macOS app.

### On your own iPhone or iPad

1. Build the engine: `scripts/build-ios.sh`.
2. Open `ios/app/TapKVM.xcodeproj` in Xcode.
3. In *Settings*, *Accounts*, sign in with your Apple account.
4. Select the target *TapKVM*. In *Signing & Capabilities*, select your team, and change the bundle identifier to a name of your own.
5. In *Build Settings*, set `TAPKVM_LIB` to `~/.cache/tapkvm/ios-build/engine/aarch64-apple-ios/release-ios`, with the full path.
6. Connect the device, select it at the top, and push *Run*.

With a free account, Apple lets the app run for seven days. Then start it from Xcode again.

### Sign it and send it to Apple

1. Sign in to Xcode with the account of the developer program (*Settings*, *Accounts*).
2. Find the team ID on the *Membership* page of developer.apple.com.
3. Run `DEVELOPMENT_TEAM=<team ID> BUILD_NUMBER=<number> scripts/build-ios.sh`. Each upload needs a higher number.
4. In Xcode, open *Window*, *Organizer*, select the archive and push *Distribute App*.

The password and the certificates stay in the Keychain of the Mac. Do not put them into the repository.

## Layout

| Place | What |
|---|---|
| `crates/tapkvm-mobile` | The engine of both phone apps: boxes, pairing, the stream, the decoder, sound, keys, recordings |
| `ios/src`, `ios/tapkvm.h` | The C functions between Swift and the engine. One call takes a name and JSON |
| `ios/app/TapKVM/AppModel.swift` | The state and the rules of the screens |
| `ios/app/TapKVM/*Screen.swift`, `Sheets.swift` | The SwiftUI screens |
| `ios/app/TapKVM/VideoHardware.swift` | VideoToolbox. When it fails, the engine goes on in software |
| `ios/app/TapKVM/Glue.swift` | What the engine needs from iOS: the picture, the speaker, and the key that seals the sign-ins |
| `ios/app/TapKVM/TouchMouse.swift`, `RealInput.swift`, `CapturedMouse.swift` | The fingers as the mouse, a real keyboard and mouse, and the captured mouse of an iPad |
| `ios/app/TapKVM/Scanner.swift` | The pairing code from the camera or a photo |
| `ios/app/TapKVM/Search.swift` | The search for boxes with Bonjour |
| `ios/app/TapKVM/Movie.swift` | The MP4 file for Photos |
| `ios/app/TapKVMTests` | The tests. They run in the simulator |

A new Swift file needs no change of the Xcode project: the project takes all files of the folder.

## Problems

| You see | Do this |
|---|---|
| The list finds no boxes, and a card names the local network | Open the iOS settings from the card, and turn on *Local Network* for TapKVM |
| The app does not start after some days | The signature of a free account ended. Start the app from Xcode again |
| The picture is wrong or late | Set *Video decoding* to *Software* |
| The app says *The snapshot is not saved* | In the iOS settings of TapKVM, allow *Photos* to add pictures |
| A box does not answer away from home | Look at *Internet address* under *Edit* in the menu of the box. The box needs [remote access](REMOTE-ACCESS.md) |

[TESTING.md](TESTING.md#what-was-tested-on-real-devices) says on which devices the app was tested.
