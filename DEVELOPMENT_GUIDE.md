# Panduan Pengembangan — Capsule Taskbar (Rust + Tauri v2)

Dokumen ini menjadi panduan arsitektur, penyiapan toolchain, dan aturan teknis untuk membangun **Capsule Taskbar v2.0** (Linux-Style Mode-Switcher Bar di Windows 10 Taskbar) menggunakan **Rust + Tauri v2**. Gunakan bersama [PRD.md](PRD.md) dan [REVERSE_ENGINEERING_REPORT.md](REVERSE_ENGINEERING_REPORT.md).

---

## 1. Status Lingkungan & Toolchain Terpasang (Diperbarui 2026-12-08)

Pemeriksaan dan instalasi pada mesin pengembangan (`Microsoft Windows NT 10.0.19045.0` — Windows 10 22H2):
- **Node.js & Frontend:** `node v26.13.0`, `npm 11.20.0`, Vite 6 + TypeScript 5 (`capsule-bar/dist`).
- **Rust Toolchain:** `rustup 1.29.3`, `rustc 1.100.1`, default target `stable-x86_64-pc-windows-gnullvm` (`%USERPROFILE%\.cargo\bin`).
- **C/C++ Linker & Resource Compiler:** `LLVM-MinGW UCRT 23.1.6` (`clang.exe`, `lld`, `windres.exe` di `%LOCALAPPDATA%\Programs\llvm-mingw-20261117-ucrt-x86_64\bin`).
- **Referensi Prototipe Lama:** `TaskbarSpace/` (C# WPF — dipertahankan utuh sebagai referensi read-only).

### Perintah Build Cepat
```powershell
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:LOCALAPPDATA\Programs\llvm-mingw-20261117-ucrt-x86_64\bin;$env:Path"
Set-Location "d:\Documents\Project\Capsule Taksbar\capsule-bar"
npm run build
Set-Location "src-tauri"
cargo build --release
```

---

## 2. Struktur Direktori Target

Pertahankan folder `TaskbarSpace/` (prototipe WPF lama) sebagai referensi read-only selama migrasi, dan bangun aplikasi baru di struktur bersih:

```text
Capsule Taksbar/
├── PRD.md
├── REVERSE_ENGINEERING_REPORT.md
├── DEVELOPMENT_GUIDE.md
├── CONTINUATION_PROMPT.md
├── TaskbarSpace/                 # Referensi legacy C# (jangan diubah/dihapus tanpa izin)
└── capsule-bar/                  # Project utama Rust + Tauri v2
    ├── index.html                # Strip UI utama (Vanilla TS + CSS murni, ultra ringan)
    ├── settings.html             # Entry point jendela Settings (on-demand)
    ├── snip.html                 # Entry point overlay seleksi area screenshot (on-demand)
    ├── package.json
    ├── tsconfig.json
    ├── vite.config.ts
    ├── src/                      # Frontend TypeScript super tipis (tanpa React/Vue berat)
    │   ├── main.ts               # State mode switcher, Canvas spektrum, drag-drop UI
    │   ├── style.css             # Tema Waybar/Polybar dark crisp (36-40px height)
    │   ├── settings.ts           # UI konfigurasi on-demand
    │   └── snip.ts               # Seleksi kotak screenshot cepat
    └── src-tauri/                # Backend Native Rust
        ├── Cargo.toml
        ├── tauri.conf.json
        └── src/
            ├── main.rs
            ├── lib.rs
            ├── taskbar.rs        # Win32 Shell_TrayWnd, MSTaskListWClass, TrayNotifyWnd, DPI, WinEventHook
            ├── window_ext.rs     # WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, SetWindowPos, EmptyWorkingSet
            ├── audio_spectrum.rs # WASAPI Loopback capture + 1024-pt Hann FFT -> 16-bin u8 + auto-sleep
            ├── media_lyrics.rs   # WinRT GSMTC session + kontrol media + LRCLIB LRC parser & cache
            ├── shelf.rs          # Rak File Sementara & Permanen + native OLE DoDragDrop keluar
            ├── clipboard.rs      # Win32 AddClipboardFormatListener (teks & PNG hash dedup)
            ├── screenshot.rs     # GDI/DXGI capture full & region -> PNG + clipboard
            └── storage.rs        # Atomic JSON config & indeks rak permanen di %LOCALAPPDATA%\CapsuleTaskbar
```

---

## 3. Aturan Inti Integrasi Windows 10 Taskbar (`taskbar.rs` & `window_ext.rs`)

1. **Deteksi Celah Kosong Presisi:**
   - Cari `Shell_TrayWnd` (`FindWindowW`). Pastikan taskbar berorientasi horizontal (`width > height`); jika vertikal, langsung sembunyikan jendela bar.
   - Cari child `ReBarWindow32` -> `MSTaskListWClass` (daftar tombol aplikasi) dan `TrayNotifyWnd` (area system tray termasuk tombol chevron `^`).
   - Pada Windows 10, `MSTaskListWClass` sering mengambil lebar penuh `ReBarWindow32` meskipun hanya sebagian kiri yang terisi ikon. Gunakan **UI Automation** (`IUIAutomation`, enumerasi bounding rectangle tombol anak di dalam `MSTaskListWClass`) untuk mendapatkan batas `right` dari ikon aplikasi paling kanan — mengadaptasi logika yang sudah terbukti di `TaskbarSpace/TaskbarLocator.cs`!
   - Celah kosong valid = `[max_app_button_right + padding, tray_notify_left - padding]`.
2. **Fail-Closed & DPI Scaling:**
   - Ambil DPI monitor taskbar menggunakan `GetDpiForMonitor` (`MDT_EFFECTIVE_DPI`). Seluruh pemosisian native wajib memakai **physical pixel** via `SetWindowPos(..., SWP_NOACTIVATE | SWP_NOZORDER)`.
   - Jika lebar kosong < `220 DIP` (sekitar `220 * dpi / 96` px), aplikasi fullscreen menutupi monitor tersebut, atau pembacaan koordinat gagal -> **sembunyikan bar (`ShowWindow(hwnd, SW_HIDE)`)**. Dilarang keras menimpa ikon aplikasi atau tray.
3. **Window Styles Non-Intrusif:**
   - Terapkan `WS_POPUP` tanpa border dan `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST`.
   - `WS_EX_NOACTIVATE` memastikan klik pada tombol Play/Pause, Mode Switcher, atau chip Clipboard **tidak mencuri fokus** dari aplikasi aktif pengguna (penting agar pengguna bisa langsung `Ctrl+V` di editornya).
4. **Ketahanan Explorer Restart & Event-Driven Reposition:**
   - Daftarkan pesan `RegisterWindowMessageW("TaskbarCreated")` melalui `SetWindowSubclass` pada HWND Tauri agar bar langsung menempel kembali saat `explorer.exe` restart.
   - Gunakan `SetWinEventHook` (`EVENT_OBJECT_LOCATIONCHANGE` / `EVENT_OBJECT_CREATE` / `EVENT_OBJECT_DESTROY` pada thread Explorer) dikombinasikan dengan timer verifikasi hemat daya (mis. tiap 1500 ms) agar responsif saat ikon aplikasi bertambah/berkurang.

---

## 4. Strategi Hemat RAM & CPU (Lebih Ringan dari Layzee)

Berdasarkan temuan REA pada `layzee.exe`:
1. **Satu Mini-WebView + On-Demand Lifecycle:**
   - Hanya jendela strip taskbar (`capsule`) yang hidup di background.
   - Jendela `settings` dan `snip` **tidak boleh dibuat saat startup** dan **tidak boleh sekadar di-`hide()`**. Buat dengan `WebviewWindowBuilder` saat dipanggil, dan biarkan benar-benar `close()` / hancur saat selesai agar proses renderer tambahannya mati total.
2. **Trimming Working Set Terkontrol (`EmptyWorkingSet`):**
   - Setelah jendela `settings` atau `snip` ditutup, atau saat bar masuk ke kondisi idle > 30 detik pertama kali setelah aktivitas berat, panggil `K32EmptyWorkingSet` (`psapi` / `kernel32`) pada proses utama (dan opsional proses anak WebView2 milik aplikasi) dengan cooldown minimal 60 detik (jangan dipanggil di dalam loop cepat agar tidak memicu *page thrashing*).
3. **Argumen Tambahan WebView2 (`additionalBrowserArgs`):**
   - Matikan fitur Chromium yang tidak relevan pada konfigurasi Tauri WebView2 (mis. `--disable-features=msWebOOUI,msPdfOOUI,TranslateUI`, `--disable-background-networking`, `--disable-extensions`, `--disable-component-update`).
4. **Zero-Polling Subsystems:**
   - **Spektrum Audio (`audio_spectrum.rs`):** Gunakan WASAPI Loopback (`IMMDeviceEnumerator` -> `IAudioClient` dengan `AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK`). Jika amplitudo RMS mendekati nol selama > 2 detik, hentikan pengiriman payload ke WebView sampai sinyal audio muncul kembali. Payload IPC hanya berupa 16 angka `u8` (`0..=255`), digambar di `<canvas>` tipis tanpa re-render DOM!
   - **Clipboard (`clipboard.rs`):** Gunakan `AddClipboardFormatListener(hwnd)` sehingga kode hanya berjalan tepat ketika `WM_CLIPBOARDUPDATE` diterima dari Windows. Batasi riwayat (default 25 item) dan simpan thumbnail gambar terkompresi di disk lokal, bukan seluruh bitmap mentah di RAM.
   - **Drag-Out Native (`shelf.rs`):** Jangan memuat isi file ke JavaScript! Simpan metadata path + ikon kecil; saat pengguna memulai `mousedown` + gerak keluar pada chip file/screenshot, panggil command Rust yang mengeksekusi OLE `DoDragDrop` (`CF_HDROP`) langsung pada thread STA native.

---

## 5. Protokol Verifikasi & Pengukuran Performa

Pisahkan setiap laporan progres ke dalam 3 status eksplisit:
1. **Source Implemented**
2. **Release Build Passed (`cargo tauri build` / `cargo check --release`)**
3. **Runtime Verified on Windows 10 (`10.0.19045`)**

Untuk mengklaim target **"Sangat Ringan"**:
- Jalankan build **Release** (bukan `tauri dev` yang memuat Vite HMR!).
- Biarkan warm-up 60 detik dengan Settings tertutup.
- Hitung **total Working Set / Private Bytes seluruh process tree** (`capsule-bar.exe` + seluruh child `msedgewebview2.exe` yang memiliki `ParentProcessId` ke aplikasi kita) menggunakan PowerShell `Get-CimInstance Win32_Process`.
- Ukur rata-rata CPU selama 60 detik pada dua skenario: (A) Idle tanpa musik, dan (B) Musik menyala dengan spektrum realtime + lirik berjalan.
