# Design Direction: Capsule Taskbar (Material Design 3)

## Identity & Purpose
Capsule Taskbar is a native Windows 10 taskbar capsule styled with **Material Design 3 (M3)** tonal surfaces. It sits cleanly in the horizontal Windows 10 taskbar gap left of the tray chevron (`^`), combining real-time audio spectrum + synced lyrics, temporary/permanent file shelf, and clipboard/screenshot management inside a single 36px stadium pill without floating desktop popups.

## App-Screen Direction (design-taste-frontend)
- **Screen's One Question:**
  - *Taskbar Capsule*: "What is playing right now, and how do I grab my recent files, clips, or screenshots in one click?"
  - *Settings*: "How do I tune the capsule's theme, width, and system behavior?"
- **Face & Signature Element:** M3 tonal surfaces (`surface-container-lowest` -> `surface-container` -> `surface-container-high` -> `secondary-container`) with stadium-pill geometry (`9999px`) and a live 16-bar tonal audio spectrum in `--md-sys-color-primary` as the single data hue.
- **No Slop / Flat Surfaces:** Zero gradients, zero glows, zero drop shadows at rest, zero decorative emojis, zero harsh 1px outline boxes around every chip. Hierarchy comes from M3 surface tone steps, state layers, and clear typography.

## Material Design 3 Token System
- **Dark Scheme (`m3-dark`, tuned for Windows 10 dark taskbar):**
  - `surface-container-lowest`: `#101318` (shell), `surface-container`: `#1a1e26`, `surface-container-high`: `#242934`, `surface-container-highest`: `#2f3542`
  - `secondary-container`: `#23415a` / `on-secondary-container`: `#d0e6ff` (M3 active indicator pill & selected segment)
  - `primary`: `#8ec5ff` / `on-primary`: `#003258` (live spectrum bars & M3 toggle switches)
  - `on-surface`: `#e4e7ee` (> 13:1 contrast), `on-surface-variant`: `#a7b0bf` (> 6.8:1 contrast)
- **Light Scheme (`m3-light`, tuned for Windows 10 light taskbar):**
  - `surface-container-lowest`: `#f4f6fa` (shell), `surface-container`: `#e9edf5`, `surface-container-high`: `#dee4f0`, `surface-container-highest`: `#d2dae8`
  - `secondary-container`: `#cde5ff` / `on-secondary-container`: `#08304f`
  - `primary`: `#1a65a6` / `on-primary`: `#ffffff`
  - `on-surface`: `#181c22` (> 14:1 contrast), `on-surface-variant`: `#454d5b` (> 6.4:1 contrast)
