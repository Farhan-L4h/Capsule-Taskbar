use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use tokio::sync::mpsc::UnboundedSender;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
use windows::Win32::System::DataExchange::AddClipboardFormatListener;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, PROCESS_QUERY_INFORMATION,
    PROCESS_SET_QUOTA,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::Shell::{
    DefSubclassProc, DragAcceptFiles, DragFinish, DragQueryFileW, FileOpenDialog, IFileOpenDialog,
    SetWindowSubclass, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, HDROP, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, FindWindowW, GetForegroundWindow, GetWindow, GetWindowLongPtrW,
    GetWindowThreadProcessId, IsWindowVisible, RegisterWindowMessageW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, EVENT_SYSTEM_CAPTUREEND, EVENT_SYSTEM_FOREGROUND,
    GWL_EXSTYLE, GW_HWNDPREV, HWND_NOTOPMOST, HWND_TOPMOST, MSGFLT_ALLOW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOREDRAW, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_RESTORE,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_CLIPBOARDUPDATE, WM_COPYDATA,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_DROPFILES, WM_SETTINGCHANGE, WS_EX_APPWINDOW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};

#[derive(Debug, Clone)]
pub enum NativeWindowSignal {
    TaskbarChanged,
    ForegroundChanged,
    ClipboardUpdated,
    FilesDropped(Vec<String>),
}

static SIGNAL_TX: OnceLock<UnboundedSender<NativeWindowSignal>> = OnceLock::new();
static TASKBAR_CREATED_MSG: AtomicU64 = AtomicU64::new(0);
static LAST_TRIM_EPOCH_SECS: AtomicU64 = AtomicU64::new(0);

unsafe extern "system" fn foreground_winevent_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if let Some(tx) = SIGNAL_TX.get() {
        let _ = tx.send(NativeWindowSignal::ForegroundChanged);
    }
}

pub fn install_capsule_window_hooks(hwnd_raw: isize, tx: UnboundedSender<NativeWindowSignal>) {
    let hwnd = HWND(hwnd_raw as *mut _);
    let _ = SIGNAL_TX.set(tx);

    unsafe {
        let msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        TASKBAR_CREATED_MSG.store(msg as u64, Ordering::Relaxed);

        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let new_ex = (ex_style & !(WS_EX_APPWINDOW.0 as isize))
            | (WS_EX_TOOLWINDOW.0 as isize)
            | (WS_EX_NOACTIVATE.0 as isize)
            | (WS_EX_TOPMOST.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex);

        let _ = AddClipboardFormatListener(hwnd);
        DragAcceptFiles(hwnd, true);
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_DROPFILES, MSGFLT_ALLOW, None);
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, None);
        let _ = ChangeWindowMessageFilterEx(hwnd, 0x0049, MSGFLT_ALLOW, None); // WM_COPYGLOBALDATA
        let _ = SetWindowSubclass(hwnd, Some(capsule_subclass_proc), 0xCA95, 0);
        // Instant notification when user switches apps, opens/closes Start Menu, or clicks Shell_TrayWnd
        let _ = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(foreground_winevent_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        let _ = SetWinEventHook(
            EVENT_SYSTEM_CAPTUREEND,
            EVENT_SYSTEM_CAPTUREEND,
            None,
            Some(foreground_winevent_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
    }
}

unsafe extern "system" fn capsule_subclass_proc(
    hwnd: HWND,
    umsg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uidsubclass: usize,
    _dwrefdata: usize,
) -> LRESULT {
    let tb_created = TASKBAR_CREATED_MSG.load(Ordering::Relaxed) as u32;
    if (tb_created != 0 && umsg == tb_created)
        || umsg == WM_DISPLAYCHANGE
        || umsg == WM_DPICHANGED
        || umsg == WM_SETTINGCHANGE
    {
        if let Some(tx) = SIGNAL_TX.get() {
            let _ = tx.send(NativeWindowSignal::TaskbarChanged);
        }
    } else if umsg == WM_CLIPBOARDUPDATE {
        if let Some(tx) = SIGNAL_TX.get() {
            let _ = tx.send(NativeWindowSignal::ClipboardUpdated);
        }
    } else if umsg == WM_DROPFILES {
        let hdrop = HDROP(wparam.0 as *mut _);
        let count = DragQueryFileW(hdrop, 0xFFFFFFFF, None);
        let mut paths = Vec::new();
        for i in 0..count {
            let len = DragQueryFileW(hdrop, i, None) as usize;
            if len > 0 {
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(hdrop, i, Some(&mut buf));
                let s = String::from_utf16_lossy(&buf[..len]).to_string();
                if !s.is_empty() {
                    paths.push(s);
                }
            }
        }
        DragFinish(hdrop);
        if !paths.is_empty() {
            if let Some(tx) = SIGNAL_TX.get() {
                let _ = tx.send(NativeWindowSignal::FilesDropped(paths));
            }
        }
        return LRESULT(0);
    }

    DefSubclassProc(hwnd, umsg, wparam, lparam)
}

pub fn apply_capsule_bounds(hwnd_raw: isize, x: i32, y: i32, width: i32, height: i32) {
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

/// Returns true if Shell_TrayWnd is currently stacked ABOVE our capsule in Z-order
/// (which happens whenever the user opens/closes Windows 10 Start Menu or clicks the taskbar).
unsafe fn is_taskbar_above_capsule(capsule_hwnd: HWND) -> bool {
    let Ok(taskbar) = FindWindowW(w!("Shell_TrayWnd"), None) else {
        return false;
    };
    if taskbar.0.is_null() {
        return false;
    }
    // Walk windows ABOVE capsule_hwnd (GW_HWNDPREV moves toward the top of the Z-order).
    // Windows 10 desktops often have 200+ invisible IME/DWM topmost HWNDs, so allow up to 4096.
    let mut cur = GetWindow(capsule_hwnd, GW_HWNDPREV).unwrap_or_default();
    let mut guard = 0usize;
    while !cur.0.is_null() && guard < 4096 {
        if cur == taskbar {
            return true;
        }
        cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
        guard += 1;
    }
    false
}

pub fn ensure_capsule_topmost(hwnd_raw: isize) {
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        if is_taskbar_above_capsule(hwnd) {
            // Force DWM to re-promote our capsule above Shell_TrayWnd when Start Menu / taskbar raised it
            let _ = SetWindowPos(
                hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
            );
        }
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

pub fn hide_capsule_window(hwnd_raw: isize) {
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        if IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut std::ffi::c_void,
    cb_data: usize,
}

type SetWindowCompositionAttributeFn =
    unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let b = hex.as_bytes();
    if b.len() != 7 || b[0] != b'#' {
        return None;
    }
    let r = u8::from_str_radix(&hex[1..3], 16).ok()?;
    let g = u8::from_str_radix(&hex[3..5], 16).ok()?;
    let bl = u8::from_str_radix(&hex[5..7], 16).ok()?;
    Some((r, g, bl))
}

/// Applies native Windows 10 DWM Blur or Acrylic behind the capsule, clipped to its
/// rounded pill/corner radius via SetWindowRgn so no square blur corners leak out.
pub fn apply_capsule_backdrop(
    hwnd_raw: isize,
    blur_style: &str,
    blur_px: u32,
    bg_hex: &str,
    theme: &str,
    width: i32,
    height: i32,
    corner_radius_px: u32,
    dpi: u32,
) {
    if hwnd_raw == 0 || width <= 0 || height <= 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        let accent_state = match blur_style {
            "blur" => 3u32,    // ACCENT_ENABLE_BLURBEHIND
            "acrylic" => 4u32, // ACCENT_ENABLE_ACRYLICBLURBEHIND
            _ => 0u32,         // ACCENT_DISABLED
        };

        if accent_state == 0 {
            let _ = SetWindowRgn(hwnd, None, true);
        } else {
            let scale = (dpi as f64 / 96.0).max(1.0);
            let r_dip = if corner_radius_px >= 20 {
                (height as f64 / scale) / 2.0
            } else {
                corner_radius_px as f64
            };
            let diameter = ((r_dip * 2.0 * scale).round() as i32).clamp(2, height);
            let rgn = CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter);
            if !rgn.is_invalid() {
                let _ = SetWindowRgn(hwnd, rgn, true);
            }
        }

        let Ok(user32) = GetModuleHandleW(w!("user32.dll")) else {
            return;
        };
        let Some(proc_addr) = GetProcAddress(user32, windows::core::s!("SetWindowCompositionAttribute")) else {
            return;
        };
        let set_wca: SetWindowCompositionAttributeFn = std::mem::transmute(proc_addr);

        let (r, g, b) = parse_hex_rgb(bg_hex).unwrap_or_else(|| {
            if theme == "m3-light" {
                (244, 246, 250)
            } else {
                (16, 19, 24)
            }
        });
        // Subtle tint alpha for Acrylic (higher blur_px -> slightly stronger frosted tint)
        let alpha: u32 = if accent_state == 4 {
            (40 + (blur_px.min(24) * 5)).clamp(40, 175)
        } else {
            0
        };
        let gradient_color = (alpha << 24) | ((b as u32) << 16) | ((g as u32) << 8) | (r as u32);

        let mut policy = AccentPolicy {
            accent_state,
            accent_flags: if accent_state != 0 { 2 } else { 0 },
            gradient_color,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attrib: 19, // WCA_ACCENT_POLICY
            pv_data: &mut policy as *mut _ as *mut std::ffi::c_void,
            cb_data: std::mem::size_of::<AccentPolicy>(),
        };
        let _ = set_wca(hwnd, &mut data);
    }
}

/// Reliably brings a secondary window (Settings or Snip) to the foreground even when
/// launched from a WS_EX_NOACTIVATE taskbar capsule or System Tray menu.
pub fn bring_window_to_front(hwnd_raw: isize, keep_topmost: bool) {
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let fg = GetForegroundWindow();
        let fg_tid = if !fg.0.is_null() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let cur_tid = GetCurrentThreadId();
        let attached = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, true).as_bool();

        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        if !keep_topmost {
            let _ = SetWindowPos(
                hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
        }
        let _ = SetForegroundWindow(hwnd);

        if attached {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }
    }
}

/// Opens a native Windows 10 multi-file picker dialog on a dedicated STA thread.
pub fn pick_files_native() -> Vec<String> {
    let handle = std::thread::spawn(|| unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mut out = Vec::new();
        if let Ok(dialog) =
            CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
        {
            if let Ok(opts) = dialog.GetOptions() {
                let _ = dialog.SetOptions(opts | FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST);
            }
            if dialog.Show(None).is_ok() {
                if let Ok(items) = dialog.GetResults() {
                    if let Ok(count) = items.GetCount() {
                        for i in 0..count {
                            if let Ok(item) = items.GetItemAt(i) {
                                if let Ok(pwstr) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                                    if let Ok(path_str) = pwstr.to_string() {
                                        if !path_str.is_empty() {
                                            out.push(path_str);
                                        }
                                    }
                                    CoTaskMemFree(Some(pwstr.0 as *const _));
                                }
                            }
                        }
                    }
                }
            }
        }
        CoUninitialize();
        out
    });
    handle.join().unwrap_or_default()
}

/// Trims inactive working-set pages for our process and owned WebView2 children,
/// guarded by a 60-second cooldown to avoid page thrashing.
pub fn trim_working_set_throttled(force: bool) {
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let last = LAST_TRIM_EPOCH_SECS.load(Ordering::Relaxed);
    if !force && now_secs.saturating_sub(last) < 60 {
        return;
    }
    LAST_TRIM_EPOCH_SECS.store(now_secs, Ordering::Relaxed);

    unsafe {
        let _ = EmptyWorkingSet(GetCurrentProcess());
        let root_pid = GetCurrentProcessId();
        let child_pids = collect_descendant_pids(root_pid);
        for pid in child_pids {
            if let Ok(handle) =
                OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_SET_QUOTA, false, pid)
            {
                let _ = EmptyWorkingSet(handle);
                let _ = CloseHandle(handle);
            }
        }
    }
}

unsafe fn collect_descendant_pids(root_pid: u32) -> Vec<u32> {
    let mut pairs = Vec::new();
    let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
        return Vec::new();
    };

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };

    if Process32FirstW(snap, &mut entry).is_ok() {
        loop {
            pairs.push((entry.th32ProcessID, entry.th32ParentProcessID));
            if Process32NextW(snap, &mut entry).is_err() {
                break;
            }
        }
    }
    let _ = CloseHandle(snap);

    let mut owned = HashSet::new();
    owned.insert(root_pid);
    let mut changed = true;
    while changed {
        changed = false;
        for &(pid, ppid) in &pairs {
            if owned.contains(&ppid) && !owned.contains(&pid) {
                owned.insert(pid);
                changed = true;
            }
        }
    }
    owned.remove(&root_pid);
    owned.into_iter().collect()
}

pub fn set_autostart_registry(enabled: bool, exe_path: &Path) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        let subkey = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        let status = RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_SET_VALUE, &mut hkey);
        if status.is_err() {
            return Err(format!("Failed to open HKCU Run key: {:?}", status));
        }

        let value_name = w!("CapsuleTaskbar");
        let res = if enabled {
            let quoted = format!("\"{}\"", exe_path.display());
            let mut wide: Vec<u16> = quoted.encode_utf16().collect();
            wide.push(0);
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            RegSetValueExW(hkey, value_name, 0, REG_SZ, Some(bytes))
        } else {
            let _ = RegDeleteValueW(hkey, PCWSTR(value_name.as_ptr()));
            windows::Win32::Foundation::WIN32_ERROR(0).into()
        };

        let _ = RegCloseKey(hkey);
        if res.is_err() && enabled {
            return Err(format!("Failed to update autostart value: {:?}", res));
        }
        Ok(())
    }
}
