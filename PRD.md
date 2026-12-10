# Product Requirements Document — Capsule Taskbar (v2.4)

**Status:** Implemented & Release Verified (Material Design 3 + Auto-Compact + Custom Appearance & Expressive Lyrics Edition)  
**Product:** Capsule Taskbar (Material Design 3 Mode-Switcher Capsule for Windows 10)  
**Primary Target OS:** Windows 10 (verified host: `10.0.19045` / 22H2), forward-compatible with Windows 11 horizontal taskbars  
**Stack:** Rust + Tauri v2 (Embedded `custom-protocol` WebView2 + On-Demand Secondary Windows + Native Win32/COM/WinRT Backend)  
**Product Relationship:** Independent reconstruction inspired by Layzee's lightweight hybrid architecture (verified via REA in [REVERSE_ENGINEERING_REPORT.md](REVERSE_ENGINEERING_REPORT.md)) and Linux bar workflows, styled with **Material Design 3 (M3)** tonal surfaces. Never patches or redistributes Layzee binaries.

---

## 1. Visi Produk

Menempatkan sebuah **kapsul Material Design 3 (*stadium pill*)** tepat di **ruang kosong horizontal Windows 10 Taskbar** — di antara deretan ikon aplikasi (`MSTaskListWClass`) dan System Tray (`TrayNotifyWnd` / panah `^`).

Alih-alih membuka banyak jendela popup yang menutupi layar atau membuat *notch* di atas layar, seluruh fitur utama diakses langsung dari dalam strip taskbar menggunakan **In-Bar Mode Switcher** (berpindah instan antar **Musik/Lirik Beranimasi + Spektrum**, **Rak File Sementara/Permanen**, dan **Utilitas Clipboard & Screenshot**). Saat tidak ada lagu diputar di Mode Musik, kapsul otomatis mengecil (**Auto-Compact**) rapi di sebelah system tray dan melebar halus dengan animasi spring saat musik mulai atau mode berpindah.

---

## 2. Sasaran Utama (Goals) & Non-Goals

### Goals
1. **Penempatan Presisi & Stabil di Taskbar Windows 10:** Hanya menempati celah kosong taskbar horizontal sebelah kiri panah tray `^`, memakai thread ringan `capsule-z-guardian` (`350ms`, `<5µs` pointer walk `GW_HWNDPREV` hingga 4096 HWND tanpa overhead UIA) untuk menjaga kapsul selalu di atas `Shell_TrayWnd` saat Start Menu dibuka/ditutup, memvalidasi fullscreen hanya bila jendela benar-benar berada di atas `Shell_TrayWnd` (`!is_first_above_second(taskbar, fg)`) dan bukan proses shell (`startmenuexperiencehost.exe`, `searchapp.exe`, `shellexperiencehost.exe`, `explorer.exe`), serta memberikan *grace window* 5 detik penuh untuk `SlotDecision::TransientMiss`.
2. **Auto-Compact & Animasi Smooth 60fps:** Otomatis mengecil saat Mode Musik idle (`150–320 px`, default `196 px`) dan melebar halus (interpolasi Win32 60fps yang aman di dalam batas ruang kosong taskbar) saat musik mulai atau berpindah ke Mode Rak File / Utilitas. Gaya animasi global dapat dipilih di Pengaturan (`Bounce Smooth`, `Fluid M3`, `Snappy`, `Minimal`).
3. **Kustomisasi Tampilan Lengkap (Blur, Warna, Ukuran, Latar):** Mendukung efek **Windows 10 Native Glass Blur & Frosted Acrylic** (`SetWindowCompositionAttribute` + `CreateRoundRectRgn` yang mengikuti sudut radius kapsul secara presisi), warna kustom **Background**, **Teks/Lirik**, **Border**, dan **Aksen dinamis menyeluruh** (otomatis menurunkan `primary`, `on-primary`, `secondary-container`, `on-secondary-container`, dan state hover/pressed untuk seluruh tombol aksi, Play/Pause, Snip/Full, tab navigasi aktif, segmented button, pin, toast, dan kontrol Pengaturan).
4. **Spektrum Audio Realtime Kustom (5 Gaya) + Gaya Animasi Lirik Kustom:** Visualizer spektrum realtime dari Rust WASAPI Loopback + AGC + 1024-pt Hann FFT dengan **5 pilihan gaya visual** (`Pill Bars`, `Equalizer Klasik + Peak Hold`, `Smooth Wave`, `Symmetric Soundwave`, `Dynamic Dots`) berdampingan dengan lirik sinkron GSMTC + LRCLIB dengan 6 pilihan gaya animasi (`Expressive`, `Smooth Swipe`, `Bounce Spring`, `Soft Fade`, `Horizontal Glide`, `Nonaktif`).
5. **Rak File (Sementara & Permanen) dengan Native OLE Drag-In & Drag-Out:** Mendaftarkan `CapsuleOleDropTarget` (`IDropTarget` dengan `CF_HDROP` + `IShellItemArray`) langsung pada HWND kapsul & child STA thread (ditambah fallback `WM_DROPFILES` dengan filter UIPI), otomatis melebarkan kapsul dari mode compact saat file diseret mendekat, dan mendukung native OLE `DoDragDrop` untuk tarik-keluar ke aplikasi Windows lain.
6. **Manajemen Clipboard & Screenshot Cepat:** Pantau riwayat clipboard teks & gambar secara event-driven (`WM_CLIPBOARDUPDATE`, 0 polling), tombol **`Snip`** meluncurkan **Snip bawaan Windows (`ms-screenclip:` / Win+Shift+S)** yang hasilnya otomatis ditangkap ke bar, serta tombol **`Full`** untuk tangkapan layar penuh.
7. **Sangat Ringan (Ultra-Lightweight):** Binary tunggal ~5,4 MB, proses utama Rust < 2 MB Working Set, total process tree setelah trim idle ~13,8 MB Working Set, dan rata-rata CPU idle **0,000%**.

### Non-Goals
- Membuat *top-screen notch*, *Dynamic Island* mengambang di atas desktop, atau dock pengganti taskbar Windows.
- Menyertakan fitur berat di luar cakupan (voice typing / engine AI lokal, waktu salat, screen-time tracker).
- Membaca kredensial, cookie, atau token akun privat Spotify/browser.

---

## 3. Arsitektur UX: Material Design 3 Stadium Capsule

Di dalam celah kosong taskbar (`tinggi 26–44px`, lebar penuh otomatis atau manual `220–1200 DIP`, compact idle `150–320 DIP`), kapsul memakai bentuk yang dapat dikustom dari kotak rapi (`4px`) hingga *stadium pill* (`9999px`) dengan 3 area:

```text
(  [Prev ▶ Next]  [Spektrum]  [Lirik / Rak File / Clipboard]   │   [ (♪) 📁 ✂ ]   │  ⚙  )
   Workspace Strip (Kiri → Kanan: Kontrol → Spektrum → Lirik)       M3 Nav Rail     Settings
```

### Mode 1: Musik, Spektrum & Lirik Beranimasi (`♪`)
- **Auto-Compact Idle:** Saat tidak ada lagu yang diputar, spektrum dan tombol Prev/Next melipat halus, kapsul menyusut ke sisi kanan dekat system tray sambil tetap menampilkan tombol Play dan mode switcher. Begitu musik aktif, kapsul memantul/melebar halus ke lebar penuh.
- **Waveform Spektrum M3:** 8–24 batang membulat (`roundRect`) terpusat vertikal dalam kapsul tonal, dihitung di Rust (WASAPI Loopback + 1024-pt Hann FFT stack-allocated `[u8; 16]`). Otomatis *sleep* (0 FPS, 0 IPC, 150ms sleep) bila hening > 2 detik atau saat pengguna berpindah ke mode lain.
- **Animasi Lirik Kustom (Swipe-In / Swipe-Out + Marquee):**
  - Baris lirik lama diklon ke `.lyric-ghost` untuk animasi keluar simultan saat baris baru masuk.
  - Pilihan gaya di Pengaturan: **Expressive (Spring Lift)**, **Smooth Swipe**, **Bounce Spring**, **Soft Fade**, **Horizontal Glide**, atau **Nonaktif**.
  - Bila baris lirik lebih panjang dari ruang kapsul, otomatis mengaktifkan **smooth horizontal marquee** dengan *edge fade mask* dan jeda saat di-hover. Menghormati `prefers-reduced-motion: reduce`.
- **Kontrol Media:** Tombol `Prev`, tombol tonal bulat `Play/Pause`, dan `Next` (GSMTC langsung + fallback tombol media Windows).

### Mode 2: Rak File — Sementara & Permanen (`📁`)
- **Auto-Switch saat Drag & Native `+` Picker:** Menarik file dari Explorer/Browser ke atas kapsul otomatis memindahkan bar ke Mode Rak File; tombol **`+`** membuka `IFileOpenDialog` multi-select.
- **M3 Segmented Button (`Sem | Perm`):**
  - **Sementara (`Sem`):** Transit file cepat untuk sesi berjalan; tombol hapus semua (`🗑`) otomatis tersembunyi bila kosong.
  - **Permanen (`Perm`):** File yang dipin (`📌`) tersimpan lintas restart di `%LOCALAPPDATA%\CapsuleTaskbar\settings.json`.
- **Native Shell Drag-Out:** Listener pointer terpasang *on-demand* saat ditekan (0 kebocoran listener) dan memicu Win32 OLE `DoDragDrop` saat diseret > 5px keluar bar.

### Mode 3: Utilitas — Clipboard & Screenshot (`✂`)
- **Tombol Filled Tonal (`Snip` & `Full`):** Tombol **`Snip`** meluncurkan **Snip bawaan Windows (`ms-screenclip:` / Win+Shift+S)** — begitu selesai snip, hasil otomatis masuk ke clipboard dan langsung muncul sebagai chip di Mode Utilitas lewat `WM_CLIPBOARDUPDATE`. Tombol **`Full`** menangkap layar penuh ke PNG + clipboard.
- **M3 Compact Input Chips:** Deretan riwayat `[TXT]`, `[IMG]`, dan `[SHOT]` dapat di-scroll dengan *mouse wheel*. Klik menyalin ulang tanpa mencuri fokus (`WS_EX_NOACTIVATE`); drag keluar chip gambar/screenshot menjatuhkan file PNG ke aplikasi lain; tombol pin menyimpan gambar ke Rak Permanen.

### Jendela Pengaturan On-Demand (`settings.html`)
Dibuat secara **asinkron (`async fn open_settings_window`)** dengan `bring_window_to_front`, menyediakan kontrol live-preview untuk:
1. **Ukuran & Posisi Kapsul:** Isi Ruang Kosong Taskbar Otomatis (`autoWidth`), Lebar Manual (`220–1200 px`), **Auto-Compact Saat Tidak Ada Musik** (`autoCompactIdle`), **Lebar Mode Compact** (`150–320 px`), Tinggi Kapsul (`26–44 px`), dan Kelengkungan Sudut (`4 px – Pill`).
2. **Konten, Lirik & Spektrum:** Ukuran Font (`10–15 px`), Lebar Spektrum (`36–128 px`), Jumlah Batang (`8–24 bar`), toggle Spektrum / Kontrol Media / Animasi Lirik, dan **Gaya Animasi Lirik** (`Expressive`, `Smooth`, `Bounce`, `Fade`, `Glide`, `Nonaktif`).
3. **Tampilan Kustom, Blur & Warna:** Tema (`Material Dark` / `Material Light`), Warna Aksen (5 preset + custom), **Gaya Animasi & Transisi Global** (`Bounce Smooth`, `Fluid M3`, `Snappy`, `Minimal`), **Efek Blur / Kaca Windows 10** (`Solid`, `Glass Blur`, `Frosted Acrylic`) + slider **Intensitas Blur/Frost** (`0–24 px`), **Warna Background**, **Warna Teks & Lirik**, **Warna Border** (masing-masing dengan tombol `Auto`), dan **Opasitas Kapsul** (`65%–100%`).
4. **Utilitas & Sistem:** Hide on Fullscreen, Batas Riwayat Clipboard (`5–80`), Autostart Windows (`HKCU\...\Run`), dan **Reset ke Default**.

---

## 4. Performa Terukur & Privasi (Baseline 2026-12-09)

Diukur pada build Release (`Windows 10 build 19045`, 4 logical core, termasuk seluruh process tree):
- **Ukuran Binary `capsule-bar.exe`:** **~5,4 MB** (dibandingkan `layzee.exe` `56,20 MB`).
- **Working Set Proses Utama (`capsule-bar.exe`):** **1,91 MB** (`Private: 5,40 MB`).
- **Total Working Set Process Tree** (`capsule-bar.exe` + proses `msedgewebview2.exe` setelah trim `EmptyWorkingSet`): **13,77 MB**.
- **Rata-rata CPU Idle (10 detik):** **0,000%**.
- **Privasi:** Seluruh data lokal di `%LOCALAPPDATA%\CapsuleTaskbar`; hanya `title`, `artist`, `album`, dan `duration` yang dikirim ke `lrclib.net` saat lagu berganti.

---

## 5. Kriteria Penerimaan (Acceptance Criteria)

1. **Stabilitas Taskbar Windows 10:** Kapsul M3 menempel presisi di celah kosong sebelah kiri chevron `^`, tetap di atas `Shell_TrayWnd` saat berganti aplikasi/klik taskbar, tidak berkedip hilang saat `Alt+Tab`/Start Menu atau transisi ikon Explorer, dan bersembunyi (*fail-closed*) saat fullscreen sejati.
2. **Auto-Compact & Animasi Smooth:** Mengecil halus saat Mode Musik idle dan melebar halus saat musik aktif atau pindah mode; gaya animasi global & gaya animasi lirik langsung berubah secara live dari Pengaturan.
3. **Custom Appearance & Blur:** Perubahan warna (accent, background, teks, border), opasitas, radius, dan efek Blur/Acrylic Windows 10 diterapkan secara live dengan sudut blur terpotong rapi sesuai radius kapsul.
4. **Mode Switcher & Zero Overflow:** Ketiga mode berpindah lancar tanpa popup, 0 overflow X/Y, 0 error konsol, dan seluruh fitur Rak File + Clipboard + Snip bawaan Windows berjalan stabil.
5. **Pengaturan Tidak Pernah Macet:** Jendela Pengaturan terbuka instan secara asinkron, menyimpan konfigurasi secara atomik, dan membebaskan memori renderer saat ditutup.
