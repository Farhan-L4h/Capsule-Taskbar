mod audio_spectrum;
mod clipboard;
mod media_lyrics;
mod screenshot;
mod shelf;
mod storage;
mod taskbar;
mod window_ext;

use clipboard::{ClipboardEntry, ClipboardStore};
use serde::{Deserialize, Serialize};
use shelf::{register_capsule_ole_drop_targets, InboundDropSignal};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use storage::{
    load_settings, now_unix_ms, sanitize_settings, save_settings_atomic, AppPaths, AppSettings,
    ShelfItem,
};
use taskbar::{interpolate_slot, SlotDecision, TaskbarScanner, TaskbarSlot};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{
    AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
use tokio::sync::{mpsc, Notify};
use window_ext::{
    apply_capsule_backdrop, apply_capsule_bounds, bring_window_to_front, ensure_capsule_topmost,
    hide_capsule_window, install_capsule_window_hooks, pick_files_native, set_autostart_registry,
    trim_working_set_throttled, NativeWindowSignal,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_core::{w, PCWSTR};

pub struct AppState {
    pub paths: AppPaths,
    pub settings: Mutex<AppSettings>,
    pub temporary_shelf: Mutex<Vec<ShelfItem>>,
    pub clipboard_store: Mutex<ClipboardStore>,
    pub music_mode_selected: AtomicBool,
    pub shelf_perm_selected: AtomicBool,
    pub file_drag_hovering: AtomicBool,
    pub last_drop_ms: AtomicU64,
    pub media_playing: Arc<AtomicBool>,
    pub audio_active: Arc<AtomicBool>,
    pub capsule_visible: AtomicBool,
    pub spectrum_gate: Arc<AtomicBool>,
    pub capsule_hwnd: AtomicIsize,
    pub dynamic_width_dip: AtomicU32,
    pub reposition_notify: Arc<Notify>,
}

impl AppState {
    fn sync_spectrum_gate(&self) {
        let active = self.music_mode_selected.load(Ordering::Relaxed)
            && self.capsule_visible.load(Ordering::Relaxed);
        self.spectrum_gate.store(active, Ordering::Relaxed);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BootstrapPayload {
    settings: AppSettings,
    temporary_shelf: Vec<ShelfItem>,
    permanent_shelf: Vec<ShelfItem>,
    clipboard_items: Vec<ClipboardEntry>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ShelfStatePayload {
    temporary_shelf: Vec<ShelfItem>,
    permanent_shelf: Vec<ShelfItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsPatch {
    auto_width: bool,
    auto_compact_idle: bool,
    compact_width_dip: u32,
    animation_style: String,
    lyric_animation_style: String,
    blur_style: String,
    blur_px: u32,
    background_color: String,
    text_color: String,
    border_color: String,
    min_width_dip: u32,
    preferred_width_dip: u32,
    max_width_dip: u32,
    capsule_height_dip: u32,
    corner_radius_px: u32,
    font_size_px: u32,
    spectrum_width_px: u32,
    spectrum_bars: u32,
    spectrum_style: String,
    show_spectrum: bool,
    show_media_controls: bool,
    animate_lyrics: bool,
    opacity_percent: u32,
    accent_color: String,
    theme: String,
    hide_on_fullscreen: bool,
    max_clipboard_items: usize,
    autostart: bool,
}

#[tauri::command]
fn get_bootstrap_state(state: State<'_, Arc<AppState>>) -> BootstrapPayload {
    let settings = state
        .settings
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();
    let temporary_shelf = state
        .temporary_shelf
        .lock()
        .map(|t| refresh_shelf_existence(&t))
        .unwrap_or_default();
    let permanent_shelf = refresh_shelf_existence(&settings.permanent_shelf);
    let clipboard_items = state
        .clipboard_store
        .lock()
        .map(|c| c.items.iter().cloned().collect())
        .unwrap_or_default();

    BootstrapPayload {
        settings,
        temporary_shelf,
        permanent_shelf,
        clipboard_items,
    }
}

fn refresh_shelf_existence(list: &[ShelfItem]) -> Vec<ShelfItem> {
    list.iter()
        .map(|item| {
            let mut copy = item.clone();
            copy.exists = std::path::Path::new(&copy.path).exists();
            copy
        })
        .collect()
}

#[tauri::command]
fn set_active_mode(
    mode: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<String, String> {
    if !matches!(mode.as_str(), "music" | "shelf" | "utility") {
        return Err("Mode tidak valid".to_string());
    }
    if let Ok(mut s) = state.settings.lock() {
        s.active_mode = mode.clone();
        let _ = save_settings_atomic(&state.paths, &s);
    }
    state
        .music_mode_selected
        .store(mode == "music", Ordering::Relaxed);
    state.sync_spectrum_gate();
    state.reposition_notify.notify_one();
    let _ = app.emit_to("capsule", "mode-changed", &mode);
    Ok(mode)
}

#[tauri::command]
fn media_control(action: String) -> Result<(), String> {
    media_lyrics::trigger_media_action(&action)
}

#[tauri::command]
fn set_dynamic_width_dip(width_dip: u32, state: State<'_, Arc<AppState>>) {
    let clamped = width_dip.clamp(180, 780);
    let prev = state.dynamic_width_dip.swap(clamped, Ordering::Relaxed);
    if prev.abs_diff(clamped) >= 4 {
        state.reposition_notify.notify_one();
    }
}

#[tauri::command]
async fn shelf_pick_files(
    permanent: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<ShelfStatePayload, String> {
    let picked = tokio::task::spawn_blocking(pick_files_native)
        .await
        .map_err(|e| e.to_string())?;
    if picked.is_empty() {
        return Ok(current_shelf_payload(&state));
    }
    shelf_add_paths(picked, permanent, app, state)
}

#[tauri::command]
fn set_shelf_tab(permanent: bool, state: State<'_, Arc<AppState>>) {
    state.shelf_perm_selected.store(permanent, Ordering::Relaxed);
}

fn add_paths_to_shelf_internal(
    paths: &[String],
    permanent: bool,
    app: &AppHandle,
    state: &Arc<AppState>,
) -> ShelfStatePayload {
    if permanent {
        if let Ok(mut s) = state.settings.lock() {
            for p in paths {
                if let Some(item) = shelf::build_shelf_item(p, true) {
                    if !s
                        .permanent_shelf
                        .iter()
                        .any(|x| x.path.eq_ignore_ascii_case(&item.path))
                    {
                        s.permanent_shelf.insert(0, item);
                    }
                }
            }
            let _ = save_settings_atomic(&state.paths, &s);
        }
    } else if let Ok(mut temp) = state.temporary_shelf.lock() {
        for p in paths {
            if let Some(item) = shelf::build_shelf_item(p, false) {
                if !temp
                    .iter()
                    .any(|x| x.path.eq_ignore_ascii_case(&item.path))
                {
                    temp.insert(0, item);
                }
            }
        }
    }

    let payload = current_shelf_payload(state);
    let _ = app.emit_to("capsule", "shelf-updated", &payload);
    payload
}

fn dispatch_inbound_drop_signal(
    sig: InboundDropSignal,
    app: &AppHandle,
    state: &Arc<AppState>,
) {
    match sig {
        InboundDropSignal::HoverEnter => {
            state.file_drag_hovering.store(true, Ordering::Relaxed);
            if let Ok(mut s) = state.settings.lock() {
                if s.active_mode != "shelf" {
                    s.active_mode = "shelf".to_string();
                    let _ = save_settings_atomic(&state.paths, &s);
                }
            }
            state.music_mode_selected.store(false, Ordering::Relaxed);
            state.sync_spectrum_gate();
            state.reposition_notify.notify_one();
            let _ = app.emit_to("capsule", "mode-changed", "shelf");
            let _ = app.emit_to("capsule", "file-drag-hover", true);
        }
        InboundDropSignal::HoverLeave => {
            state.file_drag_hovering.store(false, Ordering::Relaxed);
            state.reposition_notify.notify_one();
            let _ = app.emit_to("capsule", "file-drag-hover", false);
        }
        InboundDropSignal::Dropped(paths) => {
            state.file_drag_hovering.store(false, Ordering::Relaxed);
            let _ = app.emit_to("capsule", "file-drag-hover", false);
            if paths.is_empty() {
                return;
            }
            let now = now_unix_ms();
            let prev = state.last_drop_ms.swap(now, Ordering::Relaxed);
            if now.saturating_sub(prev) < 220 {
                return;
            }
            let perm = state.shelf_perm_selected.load(Ordering::Relaxed);
            let _ = add_paths_to_shelf_internal(&paths, perm, app, state);
            let _ = app.emit_to("capsule", "file-drag-dropped", paths.len());
        }
    }
}

#[tauri::command]
fn shelf_add_paths(
    paths: Vec<String>,
    permanent: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<ShelfStatePayload, String> {
    Ok(add_paths_to_shelf_internal(&paths, permanent, &app, &state))
}

#[tauri::command]
fn shelf_toggle_pin(
    id: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<ShelfStatePayload, String> {
    let mut moved_to_perm: Option<ShelfItem> = None;
    if let Ok(mut temp) = state.temporary_shelf.lock() {
        if let Some(pos) = temp.iter().position(|x| x.id == id) {
            let mut item = temp.remove(pos);
            item.permanent = true;
            moved_to_perm = Some(item);
        }
    }

    if let Some(item) = moved_to_perm {
        if let Ok(mut s) = state.settings.lock() {
            if !s.permanent_shelf.iter().any(|x| x.path.eq_ignore_ascii_case(&item.path)) {
                s.permanent_shelf.insert(0, item);
            }
            let _ = save_settings_atomic(&state.paths, &s);
        }
    } else {
        let mut moved_to_temp: Option<ShelfItem> = None;
        if let Ok(mut s) = state.settings.lock() {
            if let Some(pos) = s.permanent_shelf.iter().position(|x| x.id == id) {
                let mut item = s.permanent_shelf.remove(pos);
                item.permanent = false;
                moved_to_temp = Some(item);
                let _ = save_settings_atomic(&state.paths, &s);
            }
        }
        if let Some(item) = moved_to_temp {
            if let Ok(mut temp) = state.temporary_shelf.lock() {
                if !temp.iter().any(|x| x.path.eq_ignore_ascii_case(&item.path)) {
                    temp.insert(0, item);
                }
            }
        }
    }

    let payload = current_shelf_payload(&state);
    let _ = app.emit_to("capsule", "shelf-updated", &payload);
    Ok(payload)
}

#[tauri::command]
fn shelf_remove_item(
    id: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<ShelfStatePayload, String> {
    let mut removed = false;
    if let Ok(mut temp) = state.temporary_shelf.lock() {
        let before = temp.len();
        temp.retain(|x| x.id != id);
        removed = temp.len() != before;
    }
    if !removed {
        if let Ok(mut s) = state.settings.lock() {
            let before = s.permanent_shelf.len();
            s.permanent_shelf.retain(|x| x.id != id);
            if s.permanent_shelf.len() != before {
                let _ = save_settings_atomic(&state.paths, &s);
            }
        }
    }

    let payload = current_shelf_payload(&state);
    let _ = app.emit_to("capsule", "shelf-updated", &payload);
    Ok(payload)
}

#[tauri::command]
fn shelf_clear_temporary(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<ShelfStatePayload, String> {
    if let Ok(mut temp) = state.temporary_shelf.lock() {
        temp.clear();
    }
    let payload = current_shelf_payload(&state);
    let _ = app.emit_to("capsule", "shelf-updated", &payload);
    Ok(payload)
}

#[tauri::command]
fn shelf_open_item(path: String) -> Result<(), String> {
    if !std::path::Path::new(&path).exists() {
        return Err("File sudah tidak ada di lokasi asal".to_string());
    }
    unsafe {
        let mut wide: Vec<u16> = path.encode_utf16().collect();
        wide.push(0);
        let res = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        if (res.0 as isize) <= 32 {
            return Err("Gagal membuka file dengan aplikasi default Windows".to_string());
        }
    }
    Ok(())
}

#[tauri::command]
async fn start_file_drag(app: AppHandle, paths: Vec<String>) -> Result<bool, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let res = shelf::start_native_shell_drag(&paths);
        let _ = tx.send(res);
    })
    .map_err(|e| e.to_string())?;

    rx.await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn clipboard_activate_item(id: String, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let entry = state
        .clipboard_store
        .lock()
        .ok()
        .and_then(|c| c.items.iter().find(|x| x.id == id).cloned())
        .ok_or_else(|| "Item clipboard tidak ditemukan".to_string())?;

    clipboard::restore_entry_to_clipboard(&entry)
}

#[tauri::command]
fn clipboard_pin_to_shelf(
    id: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<ShelfStatePayload, String> {
    let img_path = state
        .clipboard_store
        .lock()
        .ok()
        .and_then(|c| {
            c.items
                .iter()
                .find(|x| x.id == id)
                .and_then(|x| x.image_path.clone())
        })
        .ok_or_else(|| "Hanya item gambar/screenshot yang bisa dipin ke Rak File".to_string())?;

    shelf_add_paths(vec![img_path], true, app, state)
}

#[tauri::command]
fn clipboard_remove_item(
    id: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<ClipboardEntry>, String> {
    let list = if let Ok(mut store) = state.clipboard_store.lock() {
        store.remove_by_id(&id);
        store.items.iter().cloned().collect()
    } else {
        Vec::new()
    };
    let _ = app.emit_to("capsule", "clipboard-updated", &list);
    Ok(list)
}

#[tauri::command]
fn clipboard_clear_all(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<ClipboardEntry>, String> {
    if let Ok(mut store) = state.clipboard_store.lock() {
        store.clear();
    }
    let empty: Vec<ClipboardEntry> = Vec::new();
    let _ = app.emit_to("capsule", "clipboard-updated", &empty);
    Ok(empty)
}

#[tauri::command]
async fn take_fullscreen_screenshot(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<ClipboardEntry, String> {
    let hwnd_raw = state.capsule_hwnd.load(Ordering::Relaxed);
    if hwnd_raw != 0 {
        hide_capsule_window(hwnd_raw);
        tokio::time::sleep(Duration::from_millis(55)).await;
    }

    let entry_res = screenshot::capture_fullscreen(&state.paths.screenshots_dir);
    state.reposition_notify.notify_one();

    let entry = entry_res?;
    push_clipboard_and_emit(&app, &state, entry.clone());
    Ok(entry)
}

const WEBVIEW_BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,TranslateUI --disable-background-networking --disable-extensions --disable-component-update --disable-sync";

/// Launches Windows' built-in Snip & Sketch / Snipping Tool (`ms-screenclip:`).
/// When the user finishes snipping, Windows places the image on the clipboard,
/// which our WM_CLIPBOARDUPDATE listener automatically captures into Mode Utilitas.
#[tauri::command]
async fn open_snip_overlay() -> Result<(), String> {
    unsafe {
        let res = ShellExecuteW(
            None,
            w!("open"),
            w!("ms-screenclip:"),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        if (res.0 as isize) <= 32 {
            return Err("Gagal membuka Snip bawaan Windows (ms-screenclip:)".to_string());
        }
    }
    Ok(())
}

#[tauri::command]
async fn finish_snip_capture(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<ClipboardEntry, String> {
    if let Some(snip_win) = app.get_webview_window("snip") {
        let _ = snip_win.close();
    }
    // Let DWM compose without the dim selection overlay before capturing pixels
    tokio::time::sleep(Duration::from_millis(65)).await;

    let (vx, vy, _, _) = screenshot::get_virtual_screen_bounds();
    let entry = screenshot::capture_region(
        vx + x,
        vy + y,
        width,
        height,
        &state.paths.screenshots_dir,
        "Snip",
    )?;
    push_clipboard_and_emit(&app, &state, entry.clone());
    trim_working_set_throttled(true);
    Ok(entry)
}

#[tauri::command]
fn cancel_snip_overlay(app: AppHandle) {
    if let Some(snip_win) = app.get_webview_window("snip") {
        let _ = snip_win.close();
    }
    trim_working_set_throttled(true);
}

#[tauri::command]
async fn open_settings_window(app: AppHandle) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window("settings") {
        let _ = existing.show();
        let _ = existing.unminimize();
        if let Ok(hwnd) = existing.hwnd() {
            bring_window_to_front(hwnd.0 as isize, false);
        }
        let _ = existing.set_focus();
        return Ok(());
    }

    let win = WebviewWindowBuilder::new(&app, "settings", WebviewUrl::App("settings.html".into()))
        .title("Pengaturan Capsule Taskbar")
        .inner_size(600.0, 620.0)
        .min_inner_size(480.0, 440.0)
        .resizable(true)
        .center()
        .focused(true)
        .additional_browser_args(WEBVIEW_BROWSER_ARGS)
        .build()
        .map_err(|e| e.to_string())?;

    if let Ok(hwnd) = win.hwnd() {
        bring_window_to_front(hwnd.0 as isize, false);
    }

    win.on_window_event(|event| {
        if matches!(event, WindowEvent::Destroyed) {
            // Reclaim secondary WebView memory immediately on close
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(250));
                trim_working_set_throttled(true);
            });
        }
    });

    Ok(())
}

#[tauri::command]
fn update_settings(
    patch: SettingsPatch,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<AppSettings, String> {
    let updated = {
        let mut s = state
            .settings
            .lock()
            .map_err(|_| "Gagal mengunci konfigurasi".to_string())?;
        s.auto_width = patch.auto_width;
        s.auto_compact_idle = patch.auto_compact_idle;
        s.compact_width_dip = patch.compact_width_dip;
        s.animation_style = patch.animation_style;
        s.lyric_animation_style = patch.lyric_animation_style;
        s.blur_style = patch.blur_style;
        s.blur_px = patch.blur_px;
        s.background_color = patch.background_color;
        s.text_color = patch.text_color;
        s.border_color = patch.border_color;
        s.min_width_dip = patch.min_width_dip;
        s.preferred_width_dip = patch.preferred_width_dip;
        s.max_width_dip = patch.max_width_dip;
        s.capsule_height_dip = patch.capsule_height_dip;
        s.corner_radius_px = patch.corner_radius_px;
        s.font_size_px = patch.font_size_px;
        s.spectrum_width_px = patch.spectrum_width_px;
        s.spectrum_bars = patch.spectrum_bars;
        s.spectrum_style = patch.spectrum_style;
        s.show_spectrum = patch.show_spectrum;
        s.show_media_controls = patch.show_media_controls;
        s.animate_lyrics = patch.animate_lyrics;
        s.opacity_percent = patch.opacity_percent;
        s.accent_color = patch.accent_color;
        s.theme = patch.theme;
        s.hide_on_fullscreen = patch.hide_on_fullscreen;
        s.max_clipboard_items = patch.max_clipboard_items;
        s.autostart = patch.autostart;
        *s = sanitize_settings(s.clone());
        save_settings_atomic(&state.paths, &s)?;
        s.clone()
    };

    if let Ok(exe) = std::env::current_exe() {
        let _ = set_autostart_registry(updated.autostart, &exe);
    }

    state.reposition_notify.notify_one();
    let _ = app.emit_to("capsule", "settings-updated", &updated);
    Ok(updated)
}

#[tauri::command]
fn reset_settings(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<AppSettings, String> {
    let updated = {
        let mut s = state
            .settings
            .lock()
            .map_err(|_| "Gagal mengunci konfigurasi".to_string())?;
        let keep_shelf = s.permanent_shelf.clone();
        let keep_mode = s.active_mode.clone();
        *s = AppSettings::default();
        s.permanent_shelf = keep_shelf;
        s.active_mode = keep_mode;
        save_settings_atomic(&state.paths, &s)?;
        s.clone()
    };

    if let Ok(exe) = std::env::current_exe() {
        let _ = set_autostart_registry(updated.autostart, &exe);
    }

    state.reposition_notify.notify_one();
    let _ = app.emit_to("capsule", "settings-updated", &updated);
    Ok(updated)
}

fn current_shelf_payload(state: &Arc<AppState>) -> ShelfStatePayload {
    let temporary_shelf = state
        .temporary_shelf
        .lock()
        .map(|t| refresh_shelf_existence(&t))
        .unwrap_or_default();
    let permanent_shelf = state
        .settings
        .lock()
        .map(|s| refresh_shelf_existence(&s.permanent_shelf))
        .unwrap_or_default();
    ShelfStatePayload {
        temporary_shelf,
        permanent_shelf,
    }
}

fn push_clipboard_and_emit(app: &AppHandle, state: &Arc<AppState>, entry: ClipboardEntry) {
    let max_items = state
        .settings
        .lock()
        .map(|s| s.max_clipboard_items)
        .unwrap_or(25);
    let list: Vec<ClipboardEntry> = if let Ok(mut store) = state.clipboard_store.lock() {
        store.push_entry(entry, max_items);
        store.items.iter().cloned().collect()
    } else {
        Vec::new()
    };
    let _ = app.emit_to("capsule", "clipboard-updated", &list);
}

fn setup_tray(app: &AppHandle, state: Arc<AppState>) -> Result<(), Box<dyn std::error::Error>> {
    let m_music = MenuItem::with_id(app, "mode_music", "Mode: Musik & Spektrum", true, None::<&str>)?;
    let m_shelf = MenuItem::with_id(app, "mode_shelf", "Mode: Rak File (Sem/Perm)", true, None::<&str>)?;
    let m_util = MenuItem::with_id(app, "mode_util", "Mode: Clipboard & Screenshot", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let m_snip = MenuItem::with_id(app, "snip_now", "Ambil Snip Screenshot", true, None::<&str>)?;
    let m_settings = MenuItem::with_id(app, "open_settings", "Pengaturan", true, None::<&str>)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let m_quit = MenuItem::with_id(app, "quit_app", "Keluar", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &m_music,
            &m_shelf,
            &m_util,
            &sep1,
            &m_snip,
            &m_settings,
            &sep2,
            &m_quit,
        ],
    )?;

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("Capsule Taskbar")
        .on_menu_event(move |app_handle, event| {
            match event.id().as_ref() {
                "mode_music" | "mode_shelf" | "mode_util" => {
                    let mode = match event.id().as_ref() {
                        "mode_shelf" => "shelf",
                        "mode_util" => "utility",
                        _ => "music",
                    };
                    if let Ok(mut s) = state.settings.lock() {
                        s.active_mode = mode.to_string();
                        let _ = save_settings_atomic(&state.paths, &s);
                    }
                    state
                        .music_mode_selected
                        .store(mode == "music", Ordering::Relaxed);
                    state.sync_spectrum_gate();
                    state.reposition_notify.notify_one();
                    let _ = app_handle.emit_to("capsule", "mode-changed", mode);
                }
                "snip_now" => {
                    tauri::async_runtime::spawn(async move {
                        let _ = open_snip_overlay().await;
                    });
                }
                "open_settings" => {
                    let handle = app_handle.clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = open_settings_window(handle).await;
                    });
                }
                "quit_app" => {
                    app_handle.exit(0);
                }
                _ => {}
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    let _ = builder.build(app)?;
    Ok(())
}

pub fn run() {
    let paths = AppPaths::resolve();
    let initial_settings = load_settings(&paths);
    let is_music = initial_settings.active_mode == "music";
    let spectrum_gate = Arc::new(AtomicBool::new(false));
    let media_playing = Arc::new(AtomicBool::new(false));
    let audio_active = Arc::new(AtomicBool::new(false));
    let reposition_notify = Arc::new(Notify::new());

    let initial_width = initial_settings.preferred_width_dip;
    let shared_state = Arc::new(AppState {
        paths,
        settings: Mutex::new(initial_settings),
        temporary_shelf: Mutex::new(Vec::new()),
        clipboard_store: Mutex::new(ClipboardStore::new()),
        music_mode_selected: AtomicBool::new(is_music),
        shelf_perm_selected: AtomicBool::new(false),
        file_drag_hovering: AtomicBool::new(false),
        last_drop_ms: AtomicU64::new(0),
        media_playing: media_playing.clone(),
        audio_active: audio_active.clone(),
        capsule_visible: AtomicBool::new(false),
        spectrum_gate: spectrum_gate.clone(),
        capsule_hwnd: AtomicIsize::new(0),
        dynamic_width_dip: AtomicU32::new(initial_width),
        reposition_notify: reposition_notify.clone(),
    });

    let setup_state = shared_state.clone();

    tauri::Builder::default()
        .manage(shared_state)
        .invoke_handler(tauri::generate_handler![
            get_bootstrap_state,
            set_active_mode,
            set_dynamic_width_dip,
            media_control,
            shelf_pick_files,
            set_shelf_tab,
            shelf_add_paths,
            shelf_toggle_pin,
            shelf_remove_item,
            shelf_clear_temporary,
            shelf_open_item,
            start_file_drag,
            clipboard_activate_item,
            clipboard_pin_to_shelf,
            clipboard_remove_item,
            clipboard_clear_all,
            take_fullscreen_screenshot,
            open_snip_overlay,
            finish_snip_capture,
            cancel_snip_overlay,
            open_settings_window,
            update_settings,
            reset_settings,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            setup_tray(&handle, setup_state.clone())?;

            let capsule_win = app
                .get_webview_window("capsule")
                .ok_or("Capsule main window missing")?;
            let hwnd = capsule_win.hwnd()?.0 as isize;
            setup_state.capsule_hwnd.store(hwnd, Ordering::Relaxed);

            let (sig_tx, mut sig_rx) = mpsc::unbounded_channel::<NativeWindowSignal>();
            install_capsule_window_hooks(hwnd, sig_tx);

            // Register native OLE IDropTarget on main STA thread (fixes Tauri visible:false drop target gap)
            let drop_app_init = handle.clone();
            let drop_state_init = setup_state.clone();
            register_capsule_ole_drop_targets(hwnd, move |sig| {
                dispatch_inbound_drop_signal(sig, &drop_app_init, &drop_state_init);
            });

            // Also listen to Tauri WindowEvent::DragDrop as secondary channel (deduped via last_drop_ms)
            let win_ev_app = handle.clone();
            let win_ev_state = setup_state.clone();
            capsule_win.on_window_event(move |event| {
                if let WindowEvent::DragDrop(dd) = event {
                    match dd {
                        tauri::DragDropEvent::Enter { .. } => {
                            dispatch_inbound_drop_signal(
                                InboundDropSignal::HoverEnter,
                                &win_ev_app,
                                &win_ev_state,
                            );
                        }
                        tauri::DragDropEvent::Leave => {
                            dispatch_inbound_drop_signal(
                                InboundDropSignal::HoverLeave,
                                &win_ev_app,
                                &win_ev_state,
                            );
                        }
                        tauri::DragDropEvent::Drop { paths, .. } => {
                            let list: Vec<String> = paths
                                .iter()
                                .map(|p| p.to_string_lossy().to_string())
                                .collect();
                            dispatch_inbound_drop_signal(
                                InboundDropSignal::Dropped(list),
                                &win_ev_app,
                                &win_ev_state,
                            );
                        }
                        _ => {}
                    }
                }
            });

            // Seed initial clipboard item if any exists
            if let Some(seed) =
                clipboard::capture_current_clipboard(&setup_state.paths.clipboard_img_dir)
            {
                let max_items = setup_state
                    .settings
                    .lock()
                    .map(|s| s.max_clipboard_items)
                    .unwrap_or(25);
                if let Ok(mut store) = setup_state.clipboard_store.lock() {
                    store.push_entry(seed, max_items);
                }
            }

            // Event-driven Win32 signal dispatcher (WM_CLIPBOARDUPDATE & TaskbarCreated)
            let sig_state = setup_state.clone();
            let sig_app = handle.clone();
            tauri::async_runtime::spawn(async move {
                while let Some(signal) = sig_rx.recv().await {
                    match signal {
                        NativeWindowSignal::TaskbarChanged => {
                            sig_state.reposition_notify.notify_one();
                        }
                        NativeWindowSignal::ForegroundChanged => {
                            if sig_state.capsule_visible.load(Ordering::Relaxed) {
                                let hwnd_raw = sig_state.capsule_hwnd.load(Ordering::Relaxed);
                                if hwnd_raw != 0 {
                                    ensure_capsule_topmost(hwnd_raw);
                                    // Catch delayed Shell_TrayWnd Z-order raise during Start Menu open/close
                                    let delayed_state = sig_state.clone();
                                    tauri::async_runtime::spawn(async move {
                                        for delay_ms in [120u64, 240u64] {
                                            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                                            if delayed_state.capsule_visible.load(Ordering::Relaxed) {
                                                let h = delayed_state.capsule_hwnd.load(Ordering::Relaxed);
                                                if h != 0 {
                                                    ensure_capsule_topmost(h);
                                                }
                                            }
                                        }
                                    });
                                }
                            }
                            sig_state.reposition_notify.notify_one();
                        }
                        NativeWindowSignal::ClipboardUpdated => {
                            let img_dir = sig_state.paths.clipboard_img_dir.clone();
                            let captured = tokio::task::spawn_blocking(move || {
                                clipboard::capture_current_clipboard(&img_dir)
                            })
                            .await
                            .ok()
                            .flatten();

                            if let Some(entry) = captured {
                                push_clipboard_and_emit(&sig_app, &sig_state, entry);
                            }
                        }
                        NativeWindowSignal::FilesDropped(paths) => {
                            dispatch_inbound_drop_signal(
                                InboundDropSignal::Dropped(paths),
                                &sig_app,
                                &sig_state,
                            );
                        }
                    }
                }
            });

            // Lightweight Z-order guardian (0% COM/UIA overhead, <5µs pointer walk every 350ms while visible)
            // Keeps capsule above Shell_TrayWnd even across Windows 10 Start Menu open/close animations.
            let z_state = setup_state.clone();
            std::thread::Builder::new()
                .name("capsule-z-guardian".to_string())
                .spawn(move || loop {
                    std::thread::sleep(Duration::from_millis(350));
                    if z_state.capsule_visible.load(Ordering::Relaxed) {
                        let hwnd_raw = z_state.capsule_hwnd.load(Ordering::Relaxed);
                        if hwnd_raw != 0 {
                            ensure_capsule_topmost(hwnd_raw);
                        }
                    }
                })
                .ok();

            // Dedicated Taskbar Slot Locator worker (STA COM for IUIAutomation)
            let tb_state = setup_state.clone();
            let tb_app = handle.clone();
            std::thread::Builder::new()
                .name("taskbar-locator".to_string())
                .spawn(move || unsafe {
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_time()
                        .build()
                        .ok();
                    let mut scanner = TaskbarScanner::new();
                    let mut last_slot: Option<TaskbarSlot> = None;
                    let mut last_backdrop_sig: Option<(String, u32, String, String, u32, i32, i32)> = None;
                    let mut first_miss_at: Option<Instant> = None;
                    let mut initial_trimmed = false;
                    let mut drop_reinjected = false;

                    loop {
                        let (
                            auto_fill,
                            auto_compact,
                            compact_w,
                            anim_style,
                            blur_style,
                            blur_px,
                            bg_color,
                            theme,
                            corner_r,
                            pref_w,
                            cap_h,
                            hide_fs,
                        ) = tb_state
                            .settings
                            .lock()
                            .map(|s| {
                                (
                                    s.auto_width,
                                    s.auto_compact_idle,
                                    s.compact_width_dip,
                                    s.animation_style.clone(),
                                    s.blur_style.clone(),
                                    s.blur_px,
                                    s.background_color.clone(),
                                    s.theme.clone(),
                                    s.corner_radius_px,
                                    s.preferred_width_dip,
                                    s.capsule_height_dip,
                                    s.hide_on_fullscreen,
                                )
                            })
                            .unwrap_or((
                                true,
                                true,
                                196,
                                "smooth-bounce".to_string(),
                                "none".to_string(),
                                12,
                                String::new(),
                                "m3-dark".to_string(),
                                20,
                                440,
                                36,
                                true,
                            ));
                        let cap_hwnd = tb_state.capsule_hwnd.load(Ordering::Relaxed);
                        let is_compact = auto_compact
                            && tb_state.music_mode_selected.load(Ordering::Relaxed)
                            && !tb_state.media_playing.load(Ordering::Relaxed)
                            && !tb_state.audio_active.load(Ordering::Relaxed)
                            && !tb_state.file_drag_hovering.load(Ordering::Relaxed);

                        match scanner.evaluate_slot(
                            auto_fill,
                            pref_w,
                            is_compact,
                            compact_w,
                            cap_h,
                            hide_fs,
                            cap_hwnd,
                        ) {
                            SlotDecision::Found(slot) => {
                                first_miss_at = None;
                                let was_visible = tb_state.capsule_visible.load(Ordering::Relaxed);
                                if last_slot != Some(slot) || !was_visible {
                                    if let Some(prev) = last_slot {
                                        let delta_px = (prev.width - slot.width)
                                            .abs()
                                            .max((prev.x - slot.x).abs());
                                        if was_visible && anim_style != "minimal" && delta_px >= 6 {
                                            let dur_ms: u64 = match anim_style.as_str() {
                                                "snappy" => 170,
                                                "fluid" => 260,
                                                _ => 320,
                                            };
                                            let started = std::time::Instant::now();
                                            loop {
                                                let elapsed = started.elapsed().as_millis() as f64;
                                                let t = (elapsed / dur_ms as f64).min(1.0);
                                                let cur = interpolate_slot(prev, slot, t, &anim_style);
                                                apply_capsule_bounds(
                                                    cap_hwnd, cur.x, cur.y, cur.width, cur.height,
                                                );
                                                if blur_style != "none" {
                                                    apply_capsule_backdrop(
                                                        cap_hwnd, &blur_style, blur_px, &bg_color,
                                                        &theme, cur.width, cur.height, corner_r, cur.dpi,
                                                    );
                                                }
                                                if t >= 1.0 {
                                                    break;
                                                }
                                                std::thread::sleep(Duration::from_millis(14));
                                            }
                                        } else {
                                            apply_capsule_bounds(
                                                cap_hwnd,
                                                slot.x,
                                                slot.y,
                                                slot.width,
                                                slot.height,
                                            );
                                        }
                                    } else {
                                        apply_capsule_bounds(
                                            cap_hwnd,
                                            slot.x,
                                            slot.y,
                                            slot.width,
                                            slot.height,
                                        );
                                    }
                                    last_slot = Some(slot);
                                    tb_state.capsule_visible.store(true, Ordering::Relaxed);
                                    tb_state.sync_spectrum_gate();

                                    if !drop_reinjected {
                                        drop_reinjected = true;
                                        let reinject_app = tb_app.clone();
                                        let reinject_state = tb_state.clone();
                                        std::thread::spawn(move || {
                                            std::thread::sleep(Duration::from_millis(750));
                                            let app_for_cb = reinject_app.clone();
                                            let _ = reinject_app.run_on_main_thread(move || {
                                                let h = reinject_state
                                                    .capsule_hwnd
                                                    .load(Ordering::Relaxed);
                                                let cb_app = app_for_cb.clone();
                                                let cb_state = reinject_state.clone();
                                                register_capsule_ole_drop_targets(h, move |sig| {
                                                    dispatch_inbound_drop_signal(
                                                        sig, &cb_app, &cb_state,
                                                    );
                                                });
                                            });
                                        });
                                    }
                                } else {
                                    ensure_capsule_topmost(cap_hwnd);
                                }

                                let b_sig = (
                                    blur_style.clone(),
                                    blur_px,
                                    bg_color.clone(),
                                    theme.clone(),
                                    corner_r,
                                    slot.width,
                                    slot.height,
                                );
                                if last_backdrop_sig.as_ref() != Some(&b_sig) {
                                    apply_capsule_backdrop(
                                        cap_hwnd,
                                        &blur_style,
                                        blur_px,
                                        &bg_color,
                                        &theme,
                                        slot.width,
                                        slot.height,
                                        corner_r,
                                        slot.dpi,
                                    );
                                    last_backdrop_sig = Some(b_sig);
                                }
                            }
                            SlotDecision::TransientMiss => {
                                // Keep last verified slot visible for a full 5s grace window across Explorer/Start Menu UIA hiccups
                                let started = *first_miss_at.get_or_insert_with(Instant::now);
                                if last_slot.is_some() && started.elapsed() < Duration::from_secs(5) {
                                    ensure_capsule_topmost(cap_hwnd);
                                } else if tb_state.capsule_visible.load(Ordering::Relaxed) || last_slot.is_some() {
                                    hide_capsule_window(cap_hwnd);
                                    last_slot = None;
                                    tb_state.capsule_visible.store(false, Ordering::Relaxed);
                                    tb_state.sync_spectrum_gate();
                                }
                            }
                            SlotDecision::HideNow => {
                                first_miss_at = None;
                                if tb_state.capsule_visible.load(Ordering::Relaxed) || last_slot.is_some() {
                                    hide_capsule_window(cap_hwnd);
                                    last_slot = None;
                                    tb_state.capsule_visible.store(false, Ordering::Relaxed);
                                    tb_state.sync_spectrum_gate();
                                }
                            }
                        }

                        if !initial_trimmed {
                            initial_trimmed = true;
                            std::thread::spawn(|| {
                                std::thread::sleep(Duration::from_secs(12));
                                trim_working_set_throttled(true);
                            });
                        }

                        if let Some(runtime) = &rt {
                            runtime.block_on(async {
                                let _ = tokio::time::timeout(
                                    Duration::from_millis(1200),
                                    tb_state.reposition_notify.notified(),
                                )
                                .await;
                            });
                        } else {
                            std::thread::sleep(Duration::from_millis(1200));
                        }
                    }

                    #[allow(unreachable_code)]
                    CoUninitialize();
                })
                .ok();

            // Audio Spectrum & GSMTC/LRCLIB workers (both respect spectrum_gate -> 0% CPU when hidden or in other modes)
            audio_spectrum::spawn_spectrum_worker(
                handle.clone(),
                spectrum_gate.clone(),
                audio_active,
                reposition_notify.clone(),
            );
            media_lyrics::spawn_media_lyrics_worker(
                handle,
                spectrum_gate,
                media_playing,
                reposition_notify,
            );

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Gagal menjalankan Capsule Taskbar");
}
