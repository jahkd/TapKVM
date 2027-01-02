---
version: alpha
name: TapKVM Android
description: The look of the TapKVM Android app, a calm, modern Material 3 tool to watch and control a TapKVM box from a phone or tablet. It has a light and a dark theme that follow the system or the choice in Settings.
colors:
  primary: "#0B8BC4"
  light:
    background: "#F6F8FA"
    surface: "#FFFFFF"
    surface-container: "#EEF2F6"
    outline: "#C9D2DC"
    on-surface: "#0F172A"
    on-surface-variant: "#475569"
    accent: "#0A6E9C"
    on-accent: "#FFFFFF"
    accent-container: "#D6EEF9"
    on-accent-container: "#063448"
    success: "#166534"
    warning: "#92400E"
    error: "#B91C1C"
  dark:
    background: "#0B1015"
    surface: "#141B22"
    surface-container: "#1C252F"
    outline: "#2E3A47"
    on-surface: "#E6EDF3"
    on-surface-variant: "#9AA8B6"
    accent: "#5CC8F2"
    on-accent: "#00283B"
    accent-container: "#0C3A52"
    on-accent-container: "#CDEBFA"
    success: "#4ADE80"
    warning: "#FBBF24"
    error: "#F87171"
  on-picture: "#E6EDF3"
typography:
  display:
    fontFamily: Roboto
    fontSize: 28px
    fontWeight: 400
    lineHeight: 1.29
  title:
    fontFamily: Roboto
    fontSize: 16px
    fontWeight: 500
    lineHeight: 1.5
  body:
    fontFamily: Roboto
    fontSize: 16px
    fontWeight: 400
    lineHeight: 1.5
  label:
    fontFamily: Roboto
    fontSize: 14px
    fontWeight: 500
    lineHeight: 1.43
  caption:
    fontFamily: Roboto
    fontSize: 12px
    fontWeight: 400
    lineHeight: 1.33
rounded:
  sm: 8px
  md: 12px
  lg: 16px
  xl: 28px
  full: 9999px
spacing:
  xs: 4px
  sm: 8px
  md: 12px
  lg: 16px
  xl: 24px
  touch: 48px
  card-min-width: 270px
  readable-width: 640px
motion:
  state-change:
    duration: 150ms
    delay: 0ms
    timingFunction: cubic-bezier(0.2, 0, 0, 1)
  surface-enter:
    duration: 300ms
    delay: 0ms
    timingFunction: cubic-bezier(0.05, 0.7, 0.1, 1)
  surface-exit:
    duration: 200ms
    delay: 0ms
    timingFunction: cubic-bezier(0.3, 0, 0.8, 0.15)
components:
  button-primary:
    backgroundColor: "{colors.light.accent}"
    textColor: "{colors.light.on-accent}"
    typography: "{typography.label}"
    rounded: "{rounded.full}"
    height: 40px
    padding: 24px
  button-tonal:
    backgroundColor: "{colors.light.accent-container}"
    textColor: "{colors.light.on-accent-container}"
    typography: "{typography.label}"
    rounded: "{rounded.full}"
    height: 40px
    padding: 24px
  button-outlined:
    backgroundColor: "{colors.light.background}"
    textColor: "{colors.light.accent}"
    typography: "{typography.label}"
    rounded: "{rounded.full}"
    height: 40px
    padding: 24px
  add-button:
    backgroundColor: "{colors.light.accent-container}"
    textColor: "{colors.light.on-accent-container}"
    typography: "{typography.label}"
    rounded: "{rounded.lg}"
    height: 56px
    padding: 16px
  card:
    backgroundColor: "{colors.light.surface}"
    textColor: "{colors.light.on-surface}"
    rounded: "{rounded.md}"
    padding: 16px
  sheet:
    backgroundColor: "{colors.light.surface-container}"
    textColor: "{colors.light.on-surface}"
    rounded: "{rounded.xl}"
    padding: 16px
  text-field:
    backgroundColor: "{colors.light.background}"
    textColor: "{colors.light.on-surface}"
    typography: "{typography.body}"
    rounded: "{rounded.sm}"
    height: 56px
    padding: 16px
  status-line:
    textColor: "{colors.light.on-surface-variant}"
    typography: "{typography.caption}"
    size: 8px
---

# TapKVM Android

The app for iPhone and iPad has the same colours, names and order of functions. Its controls are those of iOS ([docs/IOS.md](../docs/IOS.md)).

## Overview

TapKVM puts the screen of another computer in your hand. The app is a **quiet frame around that picture**. The video of the box is the strongest thing on screen, and the app surfaces stay back. The model is a well-made system settings app or a remote-desktop client, not a media app. It has calm neutral surfaces, one accent colour, clear type, and large touch targets.

The screens are Kotlin and Jetpack Compose with Material 3 components (D166). The app uses Material 3 parts as Android gives them, with the TapKVM colours in place of Material's own. Light and dark are both first-class. Every colour role exists in both, and every text and background pair passes WCAG AA (4.5:1).

The theme is *Auto* by default, which follows the dark theme setting of the phone. People can choose *Light* or *Dark* in Settings. The app keeps the choice.

## Colors

- **One accent**, TapKVM's cyan-blue (`primary`, the admin page's accent, D96). The light theme uses a deeper shade (`light.accent`) so white text on it passes contrast. The dark theme uses a lighter shade (`dark.accent`) with dark text on it. In Compose, the accent is Material's `primary` role.
- **Surfaces in steps:** `background` (the screen), `surface` (cards) and `surface-container` (sheets, fingerprints, the control dock, the keyboard bar, the stream-ended panel). In the dark theme, surfaces get *lighter* as they come forward, instead of using shadows.
- **Status colours** (`success`, `warning`, `error`) appear only in small dots, icons and short lines of text, never as large fills. One exception is the card that says *Nearby devices* is off, which uses the error container colour.
- The video picture is never tinted or framed with colour. Letterbox bars are pure black in both themes. A 2 px accent border around the picture shows that you control the source.
- Text and icons over the picture use `on-picture` on a black layer at 55 % to 66 %, whatever the theme.
- `Theme.kt` holds the colours. `crates/tapkvm-client/src/touch_theme.rs` holds the same values and tests their contrast.

## Typography

The Material 3 type scale with the system font (Roboto on most phones), so nothing is downloaded. The roles are `display` (the title of the empty list), `title` (the name on a card), `body` (text), `label` (buttons) and `caption` (status lines, addresses). Fingerprints, pairing codes, statistics and diagnostics use a monospace font. Sizes are in Android density-independent pixels and follow the font size of the phone.

## Layout

- **Top bars** are 48 dp high on every screen. They grow only for large text. The title is on one row with the buttons.
- **The list:** a top bar with the title ("TapKVM"). The bar has *Scan pairing code* and *Settings*. Under it are two groups, *Your boxes* and *On this network*.
- **Cards in a grid:** one column on a phone held upright. On wider windows the list becomes a grid, with cards at least 270 dp wide (`spacing.card-min-width`). The margin is 16 dp, and cards have 12 dp between them.
- **The empty list** shows an icon, *No boxes yet*, a short text, and two buttons: *Scan code* and *Type address*. With large text, the second button is under the first. *Add box* appears with the first box.
- **Settings** is a screen of its own with a back arrow. It holds *Appearance* (Auto, Light, Dark) and *Updates* (the switch *Install updates automatically*, the button *Check for updates* and one line for the state). Three rows open *Permissions*, *About* and *Diagnostics*, which are screens of their own. The page of the first start is the *Permissions* page with *Continue* and without a back arrow. On wide windows the content stays in the middle, at most 640 dp wide (`spacing.readable-width`).
- **A choice of a few values** is a row of buttons. If the labels need more room than the row has, it is a list of radio buttons.
- **The viewer upright:** a top bar, the picture, the control dock under it, then the keyboard bar when it is open.
- **The viewer in landscape** (or any window wider than it is high): the picture area takes the full width, with the control dock under it. On a phone the viewer is always landscape, also with the rotation lock on (D169). The top bar floats over the picture on a black layer.
- **Full screen** hides the bars of the app and the system bars. A swipe from the edge shows the system bars for a short time. A double tap on the picture goes in and out of full screen while you watch. In control, it is a double click. A tap shows a floating bar at the bottom (the dock). It has *Take control* or *Release*, *Statistics*, *Save snapshot*, *Start recording*, *Mute*, *Exit full screen* and *More*. In control, it also has the keys. It scrolls sideways on a narrow screen and hides after 4 seconds, but not while a sheet is open.
- **Every control is at least 48 × 48 dp** (`spacing.touch`), the Android and WCAG target size.
- Content stays clear of the status bar, the navigation bar, the display cut-out and the on-screen keyboard. The app draws edge to edge, and only the picture goes under the bars.

## Elevation & Depth

Mostly flat, with Material 3 tonal elevation. Saved boxes are elevated cards. Boxes on this network are outlined cards, so the two groups look different. Sheets and menus sit above the screen with a scrim behind sheets. In the dark theme, depth comes from lighter surfaces, not shadows.

## Shapes

Material 3 shapes. Cards use `md` (12 dp) and the *Add box* button uses `lg` (16 dp). Bottom sheets use `xl` (28 dp) on their top corners. Buttons, chips and segmented buttons use `full` (pill). Text fields and menus use `sm` (8 dp). Icon badges and status dots are circles.

## Motion & Micro-interactions

Motion explains a change. It never makes anyone wait.

- **State change** (press, focus, toggle): Material 3 ripples and state layers.
- **Surface enter and exit** (sheets, menus, the keyboard bar): Material's emphasized easing, in at 300 ms, out at 200 ms.
- **Pull to refresh** shows Material's indicator while the app looks for boxes and checks the saved ones.
- Android's *Remove animations* setting turns all of this off, and Compose follows it.

## Voice & Content Strategy

Short, plain words: "Add box", "Take control", "Release", "Scan pairing code". Say what happened and what to do ("The box reports a different fingerprint. … Do not accept."). No exclamation marks, no jargon on the main screens. The app's text follows ASD-STE100 (`scripts/lib/check-ste.sh` checks the Kotlin strings).

## Components

- **Box card:** a round icon badge, the box name (`title`), a status line, and a menu button (⋮). A tap on the card opens the box. The menu has *Sign in* (*Sign in again* when the box has a sign-in), *Admin page* (when the box has a sign-in), *Edit* and *Remove*. *Admin page* opens a sheet with the button *Open admin page* and, if remote access is on, the switch *Admin page over the internet*.
- **Status line:** an 8 dp coloured dot, then words: *Online*, *Offline*, *Its tunnel leads to another box* or *Checking*, with *Not signed in* when that applies. A globe icon shows that the box has an internet address. Colour is never the only signal.
- **Nearby card:** an outlined card with a Wi-Fi badge, the name, the address and a tonal *Add* button.
- **Add box:** an extended floating button at the bottom of the list. It opens the *Add a box* sheet.
- **Bottom sheets:** each task that is not a screen opens in a sheet. Examples are *Add a box*, *Check the certificate*, *Sign in*, *Pair with this box*, *Edit* and *More*. A sheet opens fully. On a wide window it is at most 640 dp wide, in the middle.
- **Buttons:** `button-primary` for the one main action in a sheet or screen, `button-tonal` for secondary actions, `button-outlined` for *Cancel* and the rest. *Remove this box* is a text button in the error colour.
- **Text fields:** Material 3 outlined fields, Android's own. Any keyboard works, and a long press shows Android's Cut, Copy and Paste menu. The app has no paste buttons of its own.
- **Secret fields:** passwords, *Type text* and the internet address use Android's secure field (`OutlinedSecureTextField`) with an eye button. TalkBack says whether the text shows.
- **Control dock:** under the picture. *Take control* (filled) or *Release* (tonal), with a line that says who controls the source.
- **Keyboard bar:** a row of chips that scrolls sideways (Esc, Enter, Tab, Backspace, Ctrl, Alt, Shift, Win, arrows, Del, F1, F2, F5, F12, *More keys*). Ctrl, Alt, Shift and Win are filter chips that stay selected until the next key. Above the chips is the field *Type to the box* with the button *Send*. In little height, the field and the chips are in one row.
- **More sheet:** three groups with a small heading (D257). *Control* and *Picture and connection* are tiles: a symbol with its name under it. They are at least 68 dp high, with four in a row on a phone. A tile that is a switch (*Full screen*, *Statistics*) has the tonal colour while it is on. *Settings of this box* are rows of 48 dp with the value at the end: *Picture size*, *Stream quality*, *Video decoding*, *Sound* and *Mouse type*. A wide sheet has two columns of rows. The names are those of the desktop client. *Sound* opens a sheet with a volume slider and *Mute*, for the open box only. A question before an action opens in the sheet, with the action as the primary button.
- **Restart card:** over the top of the picture, under the top bar, at most 420 dp wide. It shows the time until the box restarts, the reason, and a tonal *Postpone* button if the account may use it. With large text on an upright phone, the button is under the text. A low window leaves out the reason. The card covers no control. If the keys leave no room for it, the top bar shows the time.
- **Snackbar:** short messages at the bottom of the screen. The app shows no pop-up dialogs.

## Do's and Don'ts

- Do keep one primary button per sheet or screen.
- Do test every screen in both themes, upright and in landscape, on a phone and a tablet, and at 200 % font size.
- Do use Android's own text fields, menus and back handling. Do not make your own copies of them.
- Do not put text on the accent colour before you check its contrast.
- Do not use colour alone for status.
- Do not animate the video picture or delay it for an effect.
