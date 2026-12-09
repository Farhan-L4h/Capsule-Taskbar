# Capsule Taskbar

An ultra-lightweight **Material Design 3** taskbar capsule for **Windows 10** built with **Rust + Tauri v2**. It lives cleanly inside the empty horizontal space of your Windows 10 taskbar—between your rightmost app icon and the `^` system tray chevron—with an in-bar mode switcher for **Real-Time Audio Spectrum & Synced Lyrics**, **Temporary/Permanent File Shelf**, and **Clipboard & Screenshot Utilities**.

![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011-0078D6?style=flat-square&logo=windows)
![Stack](https://img.shields.io/badge/Rust-Tauri%20v2-DEA584?style=flat-square&logo=rust)
![Binary](https://img.shields.io/badge/Binary-~5.4%20MB-2ea44f?style=flat-square)
![Idle CPU](https://img.shields.io/badge/Idle%20CPU-0.0%25-6ee7b7?style=flat-square)

---

## Key Features

### 1. Music, Real-Time Spectrum & Expressive Lyrics (`♪`)
- **Real-Time Audio Spectrum**: Native Rust WASAPI Loopback + zero-allocation 1024-pt Hann FFT visualizer (`8–24` rounded M3 bars). Automatically sleeps at **0% CPU** when silent or in other modes.
- **Synchronized Lyrics**: Reads active playback via WinRT GSMTC and fetches timed lyrics from [LRCLIB](https://lrclib.net/) (including YouTube/browser title cleanup and search fallback).
- **Custom Lyric Animation Styles**: Choose between **Expressive (Spring Lift)**, **Smooth Swipe**, **Bounce Spring**, **Soft Fade**, **Horizontal Glide**, or **Off**, plus automatic horizontal marquee with edge fade for long lines.
- **Auto-Compact When Idle**: Automatically shrinks to a sleek compact pill next to the system tray when no music is playing, then smoothly expands (60fps interpolated) when music starts or you switch modes.

### 2. File Shelf — Temporary & Permanent (`📁`)
- **Drag-In Auto-Switch**: Drag any file over the capsule to switch into Shelf mode and drop it into **Sem** (Temporary) or **Perm** (Permanent, persisted across restarts).
- **Native `+` Multi-File Picker**: Add files directly via Windows `IFileOpenDialog`.
- **Native Explorer Drag-Out**: Drag any chip directly out of the taskbar into Discord, WhatsApp, Browser, or Explorer via native Win32 OLE `DoDragDrop` (`SHCreateShellItemArrayFromIDLists` + `BHID_DataObject`).

### 3. Clipboard & Screenshot Utilities (`✂`)
- **Event-Driven Clipboard History**: Tracks text and image copies via `WM_CLIPBOARDUPDATE` (0 polling). Click any chip to re-copy without stealing window focus (`WS_EX_NOACTIVATE`), or drag image chips out as PNG files.
- **Native Windows Snip (`Snip`) & Fullscreen (`Full`)**: Launches Windows' built-in `ms-screenclip:` (`Win+Shift+S`) and automatically captures the snipped image straight into your bar.

### 4. Deep Customization & Native Windows 10 Blur
Open **Settings (`⚙`)** for live-preview customization:
- **Sizing & Placement**: Auto-fill empty taskbar gap or manual width (`220–1200 px`), Auto-Compact idle width (`150–320 px`), height (`26–44 px`), corner radius (`4 px` to full Stadium Pill).
- **Native Windows 10 Blur & Acrylic**: Real DWM `Glass Blur` and `Frosted Acrylic` (`SetWindowCompositionAttribute`) clipped cleanly to your capsule's exact corner radius (`CreateRoundRectRgn`).
- **Custom Colors**: Material Dark / Light themes + custom **Accent**, **Background**, **Text/Lyrics**, and **Border** colors + **Opacity** (`65%–100%`).
- **Global Motion Presets**: `Bounce Smooth (Spring)`, `Fluid M3`, `Snappy`, or `Minimal`.

---

## Performance & Privacy

Measured on Windows 10 (`10.0.19045`, Release build):
- **Single Executable**: `~5.4 MB` (`capsule-bar.exe`)
- **Main Rust Process RAM**: `~1.9 MB` Working Set (`~13.8 MB` total process tree including WebView2 after idle trim)
- **Idle CPU**: `0.000%` (event-driven Win32 hooks, `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)`, `WM_CLIPBOARDUPDATE`, and gated audio/media workers)
- **Privacy**: All settings, permanent shelf items, and screenshots stay locally in `%LOCALAPPDATA%\CapsuleTaskbar`. Only track `title`, `artist`, `album`, and `duration` are sent to `lrclib.net` for lyric lookup.

---

## Build From Source

### Prerequisites
- Windows 10/11 (x64) with WebView2 Runtime (pre-installed on modern Windows)
- [Rust](https://rustup.rs/) (`stable-x86_64-pc-windows-gnullvm` + LLVM-MinGW, or MSVC toolchain)
- [Node.js](https://nodejs.org/) (v20+)

### Commands
```powershell
cd capsule-bar
npm install
npm run build

cd src-tauri
cargo test --lib
cargo build --release
```

The standalone release binary will be generated at:
- `capsule-bar/src-tauri/target/release/capsule-bar.exe`
- `capsule-bar/src-tauri/target/release/WebView2Loader.dll`

---

## Project Structure

```text
.
├── capsule-bar/
│   ├── index.html          # Main taskbar capsule UI
│   ├── settings.html       # On-demand M3 Settings window
│   ├── src/
│   │   ├── main.ts         # Capsule controller, spectrum canvas, lyric animations
│   │   ├── settings.ts     # Live settings editor
│   │   └── style.css       # Material Design 3 tokens & motion styles
│   └── src-tauri/src/
│       ├── lib.rs          # Tauri commands, tray, 60fps taskbar locator loop
│       ├── taskbar.rs      # Windows 10 UIA free-space detector & bounce easing
│       ├── window_ext.rs   # Win32 hooks, SetWinEventHook, DWM Blur/Acrylic
│       ├── audio_spectrum.rs # WASAPI Loopback + 1024-pt Hann FFT
│       ├── media_lyrics.rs # WinRT GSMTC + LRCLIB client
│       ├── shelf.rs        # Native OLE DoDragDrop & file shelf
│       ├── clipboard.rs    # Event-driven clipboard history
│       ├── screenshot.rs   # GDI fullscreen capture
│       └── storage.rs      # Atomic JSON settings persistence
├── PRD.md                  # Product Requirements Document (v2.3)
├── DEVELOPMENT_GUIDE.md    # Architecture & build guide
└── REVERSE_ENGINEERING_REPORT.md
```

---

## License

This project is an independent open-source utility built from scratch in Rust + Tauri v2.
