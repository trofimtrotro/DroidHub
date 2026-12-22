# DroidHub Design Direction

## Identity

DroidHub is a small desktop control panel for an Android emulator. The Android screen is the main character; the hub stays quiet, compact and readable next to it.

## Design Read

Reading this as: compact desktop utility for Android emulator users, in a PixelOS / Material You dark direction, dial ENERGY 1 / RHYTHM 2 / MOTION 1.

## Owner Decisions

- PixelOS / Material You dark is an explicit request from the project owner. It is a chosen reference direction, not an accidental clone (R-30).
- Dark theme only: the owner chose a single dark appearance for a utility that sits beside a bright Android window (R-21).
- Custom frameless title bar in Pixel style: owner choice, with real minimize, maximize and close controls.
- Roboto (Apache 2.0) is the UI typeface: Android-native character for the requested Pixel direction and consistent Cyrillic coverage. No uppercase tracked headings.

## Dials

- ENERGY 1: calmer than a consumer dashboard. There is exactly one focal action on the main screen.
- RHYTHM 2: one hero action, then a compact utility row, then a grouped apps area, then inline key hints. Spacing changes by role, not one uniform value everywhere.
- MOTION 1: hover, pressed and focus states only, plus the indeterminate linear progress bar while an operation is active. No decorative loops, pulses or floating motion.

## Palette

Core neutrals and one accent; semantic error tone only for destructive actions.

Green PixelOS palette, taken from the owner supplied PixelOS 14 wallpaper reference: mint background, emerald blobs and deep green text. It is translated to a dark UI with green tinted neutrals.

| Token | Value | Use |
|---|---|---|
| canvas | `#0D1310` | window background |
| surface | `#16201B` | apps panel |
| control | `#1A2620` | secondary controls and keycaps |
| raised | `#203029` | hovered tiles and controls |
| outline | `#32463C` | 1px window edge and separators |
| text | `#E3EAE5` | primary labels |
| text secondary | `#C1CCC5` | status, button labels |
| text muted | `#9CAAA1` | supporting labels |
| accent | `#86E0AE` | primary action, active progress, real status indicator |
| on accent | `#06301E` | text and icon on the primary action |
| error | `#F2B8B5` | destructive Stop action only |
| error surface | `#332125` | Stop button background |

The mint accent is deliberately limited to the primary action and the active progress / state indicator. It is not used on every icon, card and border. The green tint of neutral surfaces ties the dark UI to the PixelOS reference without becoming a gradient or glow.

## Typography

- Roboto Regular 400, Medium 500, Bold 700.
- Title: 20px Medium. Button labels: 14px Medium. Body: 13px Regular. Supporting: 12px Regular.
- No wide tracked uppercase section labels. Labels use normal sentence case.

## Shape and Spacing

Radius scale is hierarchical, not all pills:

- window: 22px
- apps panel: 20px
- primary focal action: 26px pill (the one deliberate pill)
- secondary controls and inputs: 12px
- app icons: 15px squircle
- keycaps: 7px

Spacing scale: 4, 8, 12, 16, 20, 24 px. The main action carries 20px top and bottom breathing room; grouped sections are separated by 18px to 22px.

## Iconography

Icons are filled Android / Material-style glyphs chosen for the Pixel reference: home for Desktop, sliders for Settings, download tray for Install APK, stop square for Stop. They are plain shapes, not a thin-stroke icon library. The app icon is the existing DroidHub robot mark.

## Why Each Decision Exists

- Dark surface: owner picked dark-only PixelOS direction for a utility shown beside a bright Android screen.
- Mint green accent: comes from the PixelOS reference image and marks the single primary action.
- One pill only on the primary action: gives a clear focal point without making every control a capsule (R-11).
- Flat tonal surfaces instead of outlined cards inside cards: keeps grouping readable without nested boxes.
- Status dot without glow or capsule: it marks a real run state, not decoration.
- Inline key hints without pill chips: keys stay scannable while actions remain the visual priority.
- Real states only: loading progress, Cancel, empty apps hint and placeholder tiles are shown as what they are; no fake counts or fake installed apps.

## States

- Stopped: status line, Desktop action, Settings, Install APK; Stop disabled or hidden.
- Starting / loading: same layout plus status line "Запуск эмулятора…" and a linear progress row with Cancel.
- Running: status "Эмулятор работает"; desktop action shows or focuses the emulator window.
- Apps: empty state explains how to add an app; populated state shows real installed app icons from `icons\`.
- Error: dialog with the actual error text.
- Drag and drop: drop target is the whole window; the apps panel carries the short drop hint.
