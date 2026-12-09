# Capsule Taskbar (Rust + Tauri v2)

Bar bergaya Linux (Waybar / Polybar) yang tertambat di ruang kosong horizontal **Windows 10 Taskbar** (sebelah kiri panah system tray `^`) dengan **In-Bar Mode Switcher** agar minim popup.

## Cara Langsung Menjalankan (Siap Pakai)

Buka folder [`release/`](../release/) dari Windows File Explorer lalu klik dua kali **`capsule-bar.exe`** (`WebView2Loader.dll` harus tetap berada satu folder dengan `capsule-bar.exe`).

- **Ganti Mode**: Klik ikon di rail kiri (`♪` Musik, `📁` Rak File, `✂` Clipboard & Screenshot) atau *scroll wheel* tepat di atas rail kiri.
- **Buka Pengaturan**: Klik ikon gerigi di sisi kanan bar, klik kanan pada bar, atau klik ikon **Capsule Taskbar** di System Tray.
- **Keluar**: Klik kanan ikon **Capsule Taskbar** di System Tray -> **Keluar**.

## Fitur Utama (3 Mode Inline)

1. **Mode Musik, Spektrum & Lirik (`♪`)**
   - Visualisasi spektrum audio 16-bar realtime (`<canvas>` ~30 FPS) dari **WASAPI Loopback + 1024-pt Hann FFT** di Rust (otomatis *sleep* 0 FPS / 0% CPU saat hening atau saat bar berpindah ke mode lain).
   - 1 baris lirik lagu tersinkronisasi dari sesi media Windows (**WinRT GSMTC**) + **LRCLIB** (`lrclib.net`), lengkap dengan fallback pencarian untuk pemutar browser seperti YouTube Music.
   - Kontrol media cepat (`Prev`, `Play/Pause`, `Next`) dengan fallback tombol media Windows.

2. **Mode Rak File Sementara & Permanen (`📁`)**
   - Tarik (*drag*) file dari Explorer/Browser ke bar -> otomatis berpindah ke Mode Rak File.
   - Sub-tab inline **`Sem`** (transit sementara sesi berjalan) & **`Perm`** (pin permanen lintas restart di `%LOCALAPPDATA%\CapsuleTaskbar\settings.json`).
   - **Native Shell Drag-Out**: tarik chip file keluar dari bar menggunakan **Win32 OLE `DoDragDrop` (`SHCreateShellItemArrayFromIDLists` + `BHID_DataObject`)** langsung ke WhatsApp, Discord, Browser, atau Explorer.

3. **Mode Utilitas Clipboard & Screenshot (`✂`)**
   - Pantau riwayat teks & gambar clipboard secara event-driven (**`WM_CLIPBOARDUPDATE`**, tanpa timer polling).
   - Tombol cepat **`Snip`** (seleksi area layar *on-demand*, langsung dihancurkan dari RAM setelah selesai) & **`Full`** (layar penuh) -> simpan PNG + otomatis salin ke clipboard.
   - Klik chip untuk salin ulang tanpa mencuri fokus jendela aktif (`WS_EX_NOACTIVATE`); tarik keluar chip gambar/screenshot untuk drop file PNG ke aplikasi lain, atau klik pin untuk simpan ke Rak Permanen.

## Hasil Pengukuran Performa Aktual (Build Release, Windows 10 `10.0.19045`)

Diukur setelah warm-up 15 detik + pemangkasan working set idle (`EmptyWorkingSet`, seluruh process tree dihitung menggunakan `Win32_Process`):

| Metrik | Hasil Terukur |
|---|---|
| Ukuran Binary `capsule-bar.exe` | **5,40 MB** (`5.664.768` byte, dibandingkan Layzee `56,20 MB`) |
| Working Set Proses Utama (`capsule-bar.exe`) | **1,91 MB** (`Private: 5,40 MB`) |
| Total Working Set Seluruh Process Tree (`capsule-bar` + 6 proses `msedgewebview2`) | **13,77 MB** (`Total Private Commit: 111,19 MB`) |
| Rata-rata CPU Idle (sampel 10 detik, 4 logical core) | **0,000 %** |

> **Catatan Kejujuran Verifikasi:** Pengujian proses di atas dijalankan dari sesi terminal terisolasi (di mana desktop sandbox tidak memiliki `explorer.exe` `Shell_TrayWnd`, sehingga mekanisme *fail-closed* `Visible=False` terverifikasi aktif tanpa crash). Jalankan `release\capsule-bar.exe` langsung dari File Explorer di desktop Windows 10 interaktif untuk memverifikasi penambatan visual di sebelah kiri chevron `^` taskbar.

## Perintah Build Ulang dari Source

```powershell
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:LOCALAPPDATA\Programs\llvm-mingw-20261117-ucrt-x86_64\bin;$env:Path"
Set-Location "d:\Documents\Project\Capsule Taksbar\capsule-bar"
npm run build
Set-Location "src-tauri"
cargo build --release
```
