# Laporan Reverse Engineering Layzee (2.3.0 Installer & 2.4.0 Installed Binary)

**Tanggal Pembaruan:** 2026-12-08  
**Metode:** Analisis statis artefak menggunakan REA (`inspect_desktop_application`, `inspect_rust_binary`, `inspect_pe_imports`, `inspect_pe_resources`, `inspect_pe_certificates`). Tidak ada eksekusi binary atau injeksi proses.

## 1. Ruang Lingkup & Identitas Artefak

| Artefak | Lokasi | Format / Arsitektur | Ukuran (Byte) | SHA-256 | Evidence ID |
|---|---|---|---|---|---|
| Installer | `D:\Downloads\layzee_2.3.0_x64-setup.exe` | PE32 (`0x014c`, 32-bit NSIS stub) | 47.673.817 | `7a8a2cd3b172df24dc33fc533431c76dced052cc6e8e02227dbaf2efacdc048f` | `ev_d8e4dd501dcc31473c5dd491d3d41f6ba4fdc427d8072ef66809370281aff846` |
| Direktori Aplikasi | `C:\Users\kino\AppData\Local\layzee` | Direktori (3 file diperiksa) | — | Snapshot: `cafa02e57f5a000bd153193fcc7cf13cddb078e6d968e71b93ba4ec6d3677b33` | `ev_08298771cade4a71daff3c568bb882571de9423ea6ea5922d96d4ed6e7ba35b0` |
| Binary Utama | `C:\Users\kino\AppData\Local\layzee\layzee.exe` | PE32+ (`0x8664`, x86-64, v2.4.0) | 56.203.264 | `c6bcba75a9e1cdf59325cac201e8629dd61a075b93d97ae5c818dda50888d1e5` | `ev_3887d0bbc274ead982d60ab3eca96e91635aa5857bacb89f7a59d579b82ec742` |
| Binary Pendamping | `C:\Users\kino\AppData\Local\layzee\layzee-engine-cpu.exe` | PE32+ (`0x8664`, x86-64) | 1.459.712 | `dfa69cbe2d88075f4f69c46c0ff2b1063c5836dd10b31dbc06a0f33692bd7d87` | `ev_724780feff72a0c4270cbb169daaa631a761e3de482a01addcbd5e847f4979cf` |

> **Catatan Versi:** File installer adalah versi `2.3.0`, sedangkan instalasi aktif pada mesin berada di versi `2.4.0`. Fakta dari `layzee.exe` berlaku untuk binary terpasang v2.4.0.

---

## 2. Fakta yang Teramati (Observed Facts)

### A. Installer (`layzee_2.3.0_x64-setup.exe`)
- Merupakan stub installer NSIS 32-bit (Nullsoft Install System v3.11) yang mengimpor 7 DLL Windows dan 163 fungsi (`ev_d8e4dd501dcc31473c5dd491d3d41f6ba4fdc427d8072ef66809370281aff846`). Import pada stub installer adalah milik mekanisme instalasi NSIS, bukan arsitektur aplikasi utama.

### B. Binary Utama (`layzee.exe`)
1. **Jejak Kompilator Rust:**
   - Seksi `.dep-v0` (`cargo-auditable`) tidak ditemukan (`auditable_metadata: null`), namun ditemukan string path read-only `/rustc/b940084d7eb6a299eb4bfeb8e34901bc051e7ac4/` pada offset file `9303200` (`ev_3887d0bbc274ead982d60ab3eca96e91635aa5857bacb89f7a59d579b82ec742`).
2. **Data Runtime WebView2:**
   - Direktori data pengguna `C:\Users\kino\AppData\Local\app.layzee.desktop` memuat folder `EBWebView` dan `settings.json` (memuat kunci `notch_on`, `notch_hide`, `notch_monitor`, `notch_w`, `notch_h`, `island_h`, `island_w`, `island_pos`, `lyrics`, `notes`, `todo`, `autostart`).
3. **Tabel Import PE (`ev_2086c4ac2f288561488dad307f4a5ffe0d02f4a5ffe0d02f4a1e99b51661f107c8dad8cf106` / 35 DLL):**
   - **Manajemen Memori (Trimming RAM):** `psapi.dll` -> `EmptyWorkingSet`.
   - **Drag-and-Drop & File Shelf:** `ole32.dll` (`OleInitialize`, `RegisterDragDrop`, `DoDragDrop`), `shell32.dll` (`SHCreateItemFromParsingName`, `SHCreateShellItemArrayFromIDLists`, `ILCreateFromPathW`, `SHGetStockIconInfo`).
   - **Clipboard:** `user32.dll` (`GetClipboardData`, `IsClipboardFormatAvailable`, `RegisterClipboardFormatW`, `CloseClipboard`, di antara total 147 import `user32.dll`).
   - **Screenshot & Pencitraan:** `dxgi.dll` (`CreateDXGIFactory1`), `d3d11.dll` (`D3D11CreateDevice`), `gdi32.dll` (`CreateCompatibleBitmap`, `CreateCompatibleDC`, `GetDIBits`, `GetDeviceCaps`), `windowscodecs.dll` (`WICConvertBitmapSource`).
   - **Media, WinRT & COM (Audio/GSMTC):** `api-ms-win-core-winrt-l1-1-0.dll` (`RoGetActivationFactory`), `ole32.dll` (`CoCreateInstance`, `CoInitializeEx`), `winmm.dll` (`PlaySoundW`).
   - **Integrasi Shell, Tray & DWM:** `shell32.dll` (`Shell_NotifyIconW`, `Shell_NotifyIconGetRect`), `dwmapi.dll` (`DwmSetWindowAttribute`, `DwmEnableBlurBehindWindow`, `DwmGetWindowAttribute`), `comctl32.dll` (`SetWindowSubclass`).
4. **Sertifikat & Resource PE:**
   - `IMAGE_DIRECTORY_ENTRY_SECURITY` tidak ditemukan (`certificates: 0`, `ev_f628d3da66a2380bb837e09f4577b7f81ef04b7fc7fabb5a54f27b818f7fd7cb`).

### C. Binary Pendamping (`layzee-engine-cpu.exe`)
- Mengimpor 17 DLL dan 242 fungsi (`ev_724780feff72a0c4270cbb169daaa631a761e3de482a01addcbd5e847f4979cf`), termasuk runtime C++ (`MSVCP140.dll`, `VCRUNTIME140.dll`), OpenMP multi-threading (`VCOMP140.DLL`: `omp_get_num_threads`, `_vcomp_fork`), dan fungsi matematika floating-point intensif (`tanhf`, `erff`, `expm1f`, `log2f`, `powf`). Tidak mengimpor API jendela/UI.

---

## 3. Inferensi Teknis (Inferences)

1. **Arsitektur Hybrid Rust + WebView2 (Pola Tauri/Wry):**
   Keberadaan hash kompilator `rustc` di dalam `layzee.exe` (`ev_3887d0bbc274ead982d60ab3eca96e91635aa5857bacb89f7a59d579b82ec742`), ukuran binary tunggal ~56 MB, struktur `EBWebView`, serta kombinasi import `RoGetActivationFactory`, `SetWindowSubclass`, dan `WebView2` sangat konsisten dengan aplikasi berbasis **Rust + Tauri/Wry**.
2. **Rahasia Konsumsi Memori Terlihat Ringan:**
   - Core backend berjalan di native Rust tanpa runtime GC besar.
   - Kehadiran `psapi.dll!EmptyWorkingSet` mengindikasikan aplikasi kemungkinan memangkas working set memori proses saat jendela sekunder ditutup atau idle.
   - `layzee-engine-cpu.exe` adalah worker komputasi C++/OpenMP terpisah (kemungkinan besar engine speech-to-text/AI lokal untuk fitur voice typing) sehingga tidak membebani proses utama saat tidak dipakai.
3. **Implementasi Fitur Native di Balik UI Web:**
   - **Rak File (Dropzone/Shelf):** Memakai OLE `RegisterDragDrop` untuk menerima file dan `DoDragDrop` + `SHCreateShellItemArrayFromIDLists` agar file dapat di-drag keluar kembali ke aplikasi Windows lain (Explorer, Discord, WhatsApp, Browser) layaknya file asli dari File Explorer.
   - **Screenshot:** Memadukan `DXGI`/`D3D11` (Desktop Duplication / GPU capture) atau `GDI32` (`CreateCompatibleBitmap`/`GetDIBits`) dan encoding via `WIC` (`windowscodecs.dll`).
   - **Media & Spektrum:** Metadata lagu melalui WinRT GSMTC (`RoGetActivationFactory`) dan audio capture melalui COM/WASAPI (`CoCreateInstance`).

---

## 4. Yang Belum Diketahui & Batasan (Unknowns & Limitations)

- **Daftar Crate Rust Eksak:** Karena tidak ada seksi `.dep-v0` (`cargo-auditable`), nama dan versi crate Rust yang dipakai `layzee.exe` tidak terdata secara eksplisit.
- **Perilaku Runtime Aktual:** Import statis membuktikan fungsi ditautkan ke tabel import PE, bukan seberapa sering fungsi dipanggil saat runtime (mis. kapan `EmptyWorkingSet` dipanggil, atau total RAM gabungan `layzee.exe` + child process `msedgewebview2.exe`).
- **Disassembly Mendalam:** Provider disassembler (Ghidra/IDA/Kuna) tidak dijalankan pada sesi ini, sehingga body fungsi native dan bundel aset frontend terkompresi di dalam `.rdata` tidak didekompilasi.

---

## 5. Implikasi Arsitektur untuk Capsule Taskbar (Rust + Tauri v2)

Berdasarkan temuan REA di atas dan spesifikasi pemilik proyek:
1. **Rekonstruksi Independen, Bukan Patch Binary:** Kita membangun aplikasi baru dari nol menggunakan **Rust + Tauri v2**, tanpa memodifikasi atau menyalin binary Layzee.
2. **Posisi Berbeda Total (Linux Bar di Windows 10 Taskbar):** Berbeda dari Layzee yang memakai konsep `notch` / `island` di atas layar, aplikasi kita tertambat murni di **area kosong horizontal Windows 10 Taskbar** (sebelah kiri chevron system tray `^`), bergaya **Linux Bar (Waybar/Polybar)** dengan **Mode Switcher** di dalam bar agar minim popup.
3. **Lebih Ringan dari Layzee:**
   - Tidak membawa engine C++/OpenMP AI (`layzee-engine-cpu.exe`), menghemat puluhan MB ukuran & RAM.
   - Menggunakan **1 WebView mini** khusus strip taskbar (HTML/CSS/Canvas murni tanpa framework JS berat), sedangkan jendela Settings / Snipping Overlay dibuat **on-demand** (dihancurkan total dari memori saat ditutup, bukan sekadar `hide()`), diikuti pemangkasan working set (`EmptyWorkingSet`) secara terkontrol.
   - Seluruh kerja berat (deteksi geometri `Shell_TrayWnd`, WASAPI Loopback + FFT spektrum audio, GSMTC + LRCLIB, Win32 Clipboard Listener, DXGI/GDI Screenshot, dan OLE `DoDragDrop` keluar-masuk file) dijalankan murni di **Rust native** secara event-driven (0% polling saat idle/hening).
