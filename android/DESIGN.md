---
version: alpha
name: TapKVM Android
description: The look of the TapKVM Android client, a calm, modern tool to watch and control a TapKVM box from a phone or tablet. It has a light and a dark theme that follow the system.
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
typography:
  display:
    fontFamily: Ubuntu
    fontSize: 28px
    fontWeight: 500
    lineHeight: 1.25
  title:
    fontFamily: Ubuntu
    fontSize: 20px
    fontWeight: 500
    lineHeight: 1.3
  body:
    fontFamily: Ubuntu
    fontSize: 16px
    fontWeight: 400
    lineHeight: 1.5
  label:
    fontFamily: Ubuntu
    fontSize: 15px
    fontWeight: 500
    lineHeight: 1.4
  caption:
    fontFamily: Ubuntu
    fontSize: 13px
    fontWeight: 400
    lineHeight: 1.4
rounded:
  sm: 8px
  md: 12px
  lg: 20px
  full: 9999px
spacing:
  xs: 4px
  sm: 8px
  md: 12px
  lg: 16px
  xl: 24px
  touch: 48px
motion:
  state-change:
    duration: 120ms
    delay: 0ms
    timingFunction: ease-out
  surface-enter:
    duration: 220ms
    delay: 0ms
    timingFunction: cubic-bezier(0.2, 0, 0, 1)
  surface-exit:
    duration: 160ms
    delay: 0ms
    timingFunction: cubic-bezier(0.3, 0, 1, 1)
  theme-change:
    duration: 250ms
    delay: 0ms
    timingFunction: ease-in-out
components:
  button-primary:
    backgroundColor: "{colors.light.accent}"
    textColor: "{colors.light.on-accent}"
    typography: "{typography.label}"
    rounded: "{rounded.full}"
    height: 48px
    padding: 20px
  button-tonal:
    backgroundColor: "{colors.light.accent-container}"
    textColor: "{colors.light.on-accent-container}"
    typography: "{typography.label}"
    rounded: "{rounded.full}"
    height: 48px
    padding: 20px
  button-outlined:
    backgroundColor: "{colors.light.surface}"
    textColor: "{colors.light.accent}"
    typography: "{typography.label}"
    rounded: "{rounded.full}"
    height: 48px
    padding: 20px
  card:
    backgroundColor: "{colors.light.surface}"
    textColor: "{colors.light.on-surface}"
    rounded: "{rounded.lg}"
    padding: 16px
  text-field:
    backgroundColor: "{colors.light.surface-container}"
    textColor: "{colors.light.on-surface}"
    typography: "{typography.body}"
    rounded: "{rounded.md}"
    height: 48px
    padding: 12px
  status-chip:
    backgroundColor: "{colors.light.surface-container}"
    textColor: "{colors.light.on-surface-variant}"
    typography: "{typography.caption}"
    rounded: "{rounded.full}"
    padding: 8px
---

# TapKVM Android

## Overview

TapKVM puts the screen of another computer in your hand. The app is a **quiet frame around that picture**. The video of the box is the strongest thing on screen, and the app surfaces stay back. The model is a well-made system settings app or a remote-desktop client, not a media app. It has calm neutral surfaces, one accent colour, clear type, and large touch targets.

The app follows the phone's **light or dark** setting by default (*As the system*). People can also choose *Light* or *Dark* in Preferences, as on the desktop client. Both themes are first-class: every colour role exists in both, and every text/background pair passes WCAG AA (4.5:1). The tests in `crates/tapkvm-client/src/touch_theme.rs` check that.

## Colors

- **One accent**, TapKVM's cyan-blue (`primary`, the admin page's accent, D96). The light theme uses a deeper shade (`light.accent`) so white text on it passes contrast. The dark theme uses a lighter shade (`dark.accent`) with dark text on it.
- **Surfaces in three steps:** `background` (the screen), `surface` (cards, sheets) and `surface-container` (fields, chips, pressed states). In the dark theme surfaces get *lighter* as they come forward, instead of using shadows.
- **Status colours** (`success`, `warning`, `error`) appear only in small chips and icons, never as large fills.
- The video picture is never tinted or framed with colour. Letterbox bars are pure black in both themes.

## Typography

One family, Ubuntu (egui's built-in font, so nothing is downloaded), in five roles: `display` for the screen title, `title` for card headings, `body` for text, `label` for buttons, and `caption` for addresses and status. Sizes are in Android density-independent pixels. The app's text-size preference scales them all together.

## Layout

- A single column on phones, with a 16 px margin. Cards stack with 12 px between them. On tablets and in landscape, cards flow two to a row.
- **Every control is at least 48 × 48 px** (`spacing.touch`), the Android and WCAG target size.
- Content stays clear of the status bar, the navigation bar and the display cut-out (Android's content area). Only the video is drawn edge to edge, in full screen.

## Elevation & Depth

Mostly flat. Cards are separated by the `surface` / `background` step and a 1 px `outline`, with a soft shadow in the light theme only (offset 0 2, blur 8, 8 % black). Sheets and menus get a larger shadow (blur 24). In the dark theme, depth comes from lighter surfaces, not shadows.

## Shapes

Rounded but not bubbly. The radii are `lg` (20 px) for cards and sheets, `md` (12 px) for text fields, `full` (pill) for buttons and chips. Small items such as menu rows use `sm` (8 px).

## Motion & Micro-interactions

Motion explains a change. It never makes anyone wait.
- **State change** (press, hover, focus, toggle): 120 ms ease-out. Buttons darken slightly and grow 1 px while pressed.
- **Surface enter/exit** (sheets, dialogs, the keyboard bar): 220 ms in, 160 ms out, with Material's emphasized easing. Content fades and slides 8 px.
- **Theme change:** the colours cross-fade over 250 ms instead of flashing.
- Status chips **pulse gently** while connecting, then settle.
- Android's *Remove animations* setting turns all of this off, and the app follows it.

## Voice & Content Strategy

Short, plain words: "Connect", "Add a box", "Scan pairing code". Say what happened and what to do ("The box's certificate changed. Compare it with the dashboard."). No exclamation marks, no jargon on the main screens.

## Components

- **Server card:** the box name (`title`), its address (`caption`, `on-surface-variant`), a status chip, then a full-width `button-primary` *Connect* and a `button-outlined` *Settings*.
- **Buttons:** `button-primary` for the one main action on a screen, `button-tonal` for secondary actions, `button-outlined` for the rest.
- **Text fields:** filled (`surface-container`), with a 2 px accent outline when focused.
- **Status chip:** a coloured dot plus a word (Online, Connecting, Offline). Colour is never the only signal.

## Do's and Don'ts

- Do keep one primary button per screen.
- Do test every screen in both themes and at 200 % text size.
- Do not put text on the accent colour before you check its contrast.
- Do not use colour alone for status.
- Do not animate the video picture or delay it for an effect.
