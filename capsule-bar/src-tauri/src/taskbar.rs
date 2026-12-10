use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_ButtonControlTypeId,
    UIA_ControlTypePropertyId,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABM_GETSTATE, ABM_GETTASKBARPOS, ABS_AUTOHIDE, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, FindWindowW, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindow,
    GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, GW_HWNDPREV,
};
use windows_core::{w, PWSTR, VARIANT};

const MIN_TASKBAR_HEIGHT_PX: i32 = 24;
const MIN_USABLE_WIDTH_DIP: f64 = 220.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskbarSlot {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub dpi: u32,
    pub free_left: i32,
    pub free_right: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotDecision {
    Found(TaskbarSlot),
    /// Genuine reason to hide (fullscreen app, auto-hide closed, vertical taskbar, or gap < 220 DIP).
    HideNow,
    /// Temporary UI Automation hiccup while Explorer updates taskbar buttons during app switching.
    TransientMiss,
}

pub struct TaskbarScanner {
    automation: Option<IUIAutomation>,
}

impl TaskbarScanner {
    pub fn new() -> Self {
        let automation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok() };
        Self { automation }
    }

    pub fn evaluate_slot(
        &mut self,
        auto_fill: bool,
        manual_width_dip: u32,
        is_compact: bool,
        compact_width_dip: u32,
        capsule_height_dip: u32,
        hide_on_fullscreen: bool,
        capsule_hwnd_raw: isize,
    ) -> SlotDecision {
        unsafe {
            let Ok(taskbar) = FindWindowW(w!("Shell_TrayWnd"), None) else {
                return SlotDecision::HideNow;
            };
            if taskbar.0.is_null() || !IsWindowVisible(taskbar).as_bool() {
                return SlotDecision::HideNow;
            }

            let Some(bar_rect) = get_primary_taskbar_bounds(taskbar) else {
                return SlotDecision::TransientMiss;
            };
            let bar_w = bar_rect.right - bar_rect.left;
            let bar_h = bar_rect.bottom - bar_rect.top;
            // Reject vertical or collapsed taskbars (fail-closed)
            if bar_w < bar_h * 3 || bar_h < MIN_TASKBAR_HEIGHT_PX {
                return SlotDecision::HideNow;
            }

            if is_taskbar_autohide() && !is_cursor_near_rect(&bar_rect) {
                return SlotDecision::HideNow;
            }

            let monitor = MonitorFromWindow(taskbar, MONITOR_DEFAULTTONEAREST);
            if monitor.0.is_null() {
                return SlotDecision::TransientMiss;
            }

            let mut mon_info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut mon_info).as_bool() {
                return SlotDecision::TransientMiss;
            }

            if hide_on_fullscreen
                && is_monitor_covered_by_fullscreen(
                    taskbar,
                    monitor,
                    &mon_info.rcMonitor,
                    capsule_hwnd_raw,
                )
            {
                return SlotDecision::HideNow;
            }

            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_err()
                || !(72..=480).contains(&dpi_x)
            {
                return SlotDecision::TransientMiss;
            }
            let scale = dpi_x as f64 / 96.0;

            let Some(tray_left) = find_tray_left_edge(taskbar) else {
                return SlotDecision::TransientMiss;
            };
            let Some(last_btn_right) =
                self.find_last_app_button_right(taskbar, &bar_rect, tray_left, scale)
            else {
                // Explorer frequently returns transient UIA errors while switching/opening windows
                return SlotDecision::TransientMiss;
            };

            let gap_px = (8.0 * scale).round().max(6.0) as i32;
            let free_left = last_btn_right + gap_px;
            let free_right = tray_left - gap_px;
            let available_width = free_right - free_left;

            let min_dip = if is_compact {
                (compact_width_dip as f64).clamp(150.0, MIN_USABLE_WIDTH_DIP)
            } else {
                MIN_USABLE_WIDTH_DIP
            };
            let min_usable_px = (min_dip * scale).ceil() as i32;
            if available_width < min_usable_px {
                return SlotDecision::HideNow;
            }

            let (x, width) = if is_compact {
                let desired_dip = (compact_width_dip as f64).clamp(150.0, 320.0);
                let desired_px = (desired_dip * scale).round() as i32;
                let w = available_width.min(desired_px);
                (free_right - w, w)
            } else if auto_fill {
                (free_left, available_width)
            } else {
                let desired_dip = (manual_width_dip as f64).clamp(MIN_USABLE_WIDTH_DIP, 1200.0);
                let desired_px = (desired_dip * scale).round() as i32;
                let w = available_width.min(desired_px);
                (free_right - w, w)
            };

            let max_h = (bar_h - (2.0 * scale).round().max(2.0) as i32).max(24);
            let desired_h_px = ((capsule_height_dip as f64).clamp(26.0, 44.0) * scale).round() as i32;
            let height = desired_h_px.clamp(24, max_h);
            let y = bar_rect.top + (bar_h - height) / 2;

            SlotDecision::Found(TaskbarSlot {
                x,
                y,
                width,
                height,
                dpi: dpi_x,
                free_left,
                free_right,
            })
        }
    }

    unsafe fn find_last_app_button_right(
        &mut self,
        taskbar: HWND,
        bar_rect: &RECT,
        tray_left: i32,
        scale: f64,
    ) -> Option<i32> {
        let task_list = find_child_by_class(taskbar, "MSTaskListWClass")?;
        let mut list_rect = RECT::default();
        if GetWindowRect(task_list, &mut list_rect).is_err() {
            return None;
        }

        if self.automation.is_none() {
            self.automation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
        }
        let uia = self.automation.as_ref()?;

        let root = uia.ElementFromHandle(task_list).ok()?;
        let prop_val = VARIANT::from(UIA_ButtonControlTypeId.0);
        let condition = uia
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &prop_val)
            .ok()?;
        let buttons = root.FindAll(TreeScope_Descendants, &condition).ok()?;
        let count = buttons.Length().ok()?;

        if count == 0 {
            // No running or pinned app buttons; free space begins at MSTaskListWClass left edge.
            return Some(list_rect.left.max(bar_rect.left));
        }

        let max_btn_w = (300.0 * scale).ceil() as i32;
        let mut rightmost: Option<i32> = None;

        for idx in 0..count {
            let Ok(el) = buttons.GetElement(idx) else {
                continue;
            };
            let Ok(r) = el.CurrentBoundingRectangle() else {
                continue;
            };
            let w = r.right - r.left;
            let h = r.bottom - r.top;
            if w <= 0 || w > max_btn_w || h < 12 {
                continue;
            }
            let center_y = r.top + h / 2;
            if center_y < bar_rect.top || center_y > bar_rect.bottom {
                continue;
            }
            if r.left >= tray_left || r.right <= bar_rect.left {
                continue;
            }
            let clamped_right = r.right.min(tray_left);
            rightmost = Some(rightmost.map_or(clamped_right, |prev| prev.max(clamped_right)));
        }

        rightmost
    }
}

unsafe fn get_primary_taskbar_bounds(taskbar: HWND) -> Option<RECT> {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: taskbar,
        ..Default::default()
    };
    let _ = SHAppBarMessage(ABM_GETTASKBARPOS, &mut abd);
    if abd.rc.right > abd.rc.left && abd.rc.bottom > abd.rc.top {
        return Some(abd.rc);
    }

    let mut rect = RECT::default();
    if GetWindowRect(taskbar, &mut rect).is_ok() && rect.right > rect.left && rect.bottom > rect.top
    {
        return Some(rect);
    }
    None
}

unsafe fn is_taskbar_autohide() -> bool {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    let state = SHAppBarMessage(ABM_GETSTATE, &mut abd);
    (state & (ABS_AUTOHIDE as usize)) != 0
}

unsafe fn is_cursor_near_rect(rect: &RECT) -> bool {
    let mut pt = POINT::default();
    if GetCursorPos(&mut pt).is_err() {
        return false;
    }
    pt.x >= rect.left && pt.x <= rect.right && pt.y >= (rect.top - 4) && pt.y <= (rect.bottom + 4)
}

unsafe fn is_monitor_covered_by_fullscreen(
    taskbar: HWND,
    monitor: HMONITOR,
    mon_rect: &RECT,
    capsule_hwnd_raw: isize,
) -> bool {
    let fg = GetForegroundWindow();
    if fg.0.is_null()
        || fg == taskbar
        || fg.0 as isize == capsule_hwnd_raw
        || !IsWindowVisible(fg).as_bool()
    {
        return false;
    }

    let mut cloaked: u32 = 0;
    let _ = DwmGetWindowAttribute(
        fg,
        DWMWA_CLOAKED,
        &mut cloaked as *mut _ as *mut _,
        std::mem::size_of::<u32>() as u32,
    );
    if cloaked != 0 {
        return false;
    }

    let cls = get_class_name(fg);
    if is_ignored_shell_overlay_class(&cls) {
        return false;
    }

    if let Some(exe_name) = get_window_exe_basename(fg) {
        if is_ignored_shell_process(&exe_name) {
            return false;
        }
    }

    let fg_mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
    if fg_mon != monitor {
        return false;
    }

    let mut fg_rect = RECT::default();
    if GetWindowRect(fg, &mut fg_rect).is_err() {
        return false;
    }

    let covers_screen = fg_rect.left <= mon_rect.left
        && fg_rect.top <= mon_rect.top
        && fg_rect.right >= mon_rect.right
        && fg_rect.bottom >= mon_rect.bottom;
    if !covers_screen {
        return false;
    }

    // Crucial guard: if Shell_TrayWnd is stacked ABOVE fg in Z-order, the Windows taskbar
    // itself is visible on screen (e.g., Start Menu, Search, Action Center, or maximized borderless
    // behind taskbar), so we must NEVER hide the capsule!
    !is_first_above_second(taskbar, fg)
}

unsafe fn is_first_above_second(upper: HWND, lower: HWND) -> bool {
    let mut cur = GetWindow(lower, GW_HWNDPREV).unwrap_or_default();
    let mut guard = 0usize;
    while !cur.0.is_null() && guard < 4096 {
        if cur == upper {
            return true;
        }
        cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
        guard += 1;
    }
    false
}

unsafe fn get_window_exe_basename(hwnd: HWND) -> Option<String> {
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return None;
    }
    let proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(proc, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
        .is_ok();
    let _ = windows::Win32::Foundation::CloseHandle(proc);
    if !ok || len == 0 {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    full.rsplit(['\\', '/'])
        .next()
        .map(|s| s.to_ascii_lowercase())
}

pub fn is_ignored_shell_process(exe_lower: &str) -> bool {
    matches!(
        exe_lower,
        "explorer.exe"
            | "startmenuexperiencehost.exe"
            | "searchapp.exe"
            | "searchhost.exe"
            | "searchui.exe"
            | "shellexperiencehost.exe"
            | "textinputhost.exe"
            | "lockapp.exe"
    )
}

unsafe fn find_tray_left_edge(taskbar: HWND) -> Option<i32> {
    let mut min_left = i32::MAX;
    let ptr = &mut min_left as *mut i32;

    unsafe extern "system" fn enum_tray_cb(child: HWND, lparam: LPARAM) -> BOOL {
        let cls = get_class_name(child);
        if matches!(
            cls.as_str(),
            "TrayNotifyWnd"
                | "TrayClockWClass"
                | "TrayButton"
                | "TrayShowDesktopButtonWClass"
                | "TrayInputIndicatorWClass"
                | "InputIndicatorButton"
        ) {
            let mut r = RECT::default();
            if GetWindowRect(child, &mut r).is_ok() && r.right > r.left && r.bottom > r.top {
                let min_left_ref = &mut *(lparam.0 as *mut i32);
                if r.left < *min_left_ref {
                    *min_left_ref = r.left;
                }
            }
        }
        BOOL(1)
    }

    let _ = EnumChildWindows(taskbar, Some(enum_tray_cb), LPARAM(ptr as isize));
    if min_left == i32::MAX {
        None
    } else {
        Some(min_left)
    }
}

unsafe fn find_child_by_class(parent: HWND, target_class: &str) -> Option<HWND> {
    struct SearchCtx<'a> {
        target: &'a str,
        found: Option<HWND>,
    }

    unsafe extern "system" fn enum_cb(child: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut SearchCtx<'_>);
        if get_class_name(child) == ctx.target {
            ctx.found = Some(child);
            return BOOL(0);
        }
        BOOL(1)
    }

    let mut ctx = SearchCtx {
        target: target_class,
        found: None,
    };
    let _ = EnumChildWindows(parent, Some(enum_cb), LPARAM(&mut ctx as *mut _ as isize));
    ctx.found
}

pub fn is_ignored_shell_overlay_class(cls: &str) -> bool {
    matches!(
        cls,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "MultitaskingViewFrame"
            | "TaskSwitcherWnd"
            | "TaskSwitcherOverlayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "StartMenuSizingFrame"
            | "SearchPane"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "XamlExplorerHostIslandWindow"
            | "Shell_InputSwitchTopLevelWindow"
            | "LauncherTipWnd"
            | "TaskListThumbnailWnd"
    )
}

unsafe fn get_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = GetClassNameW(hwnd, &mut buf);
    if len > 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    }
}

pub fn ease_progress(t: f64, style: &str) -> f64 {
    let t = t.clamp(0.0, 1.0);
    match style {
        "smooth-bounce" => {
            // Smooth spring-like overshoot (easeOutBack with gentle c1 = 1.15)
            let c1 = 1.15;
            let c3 = c1 + 1.0;
            1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
        }
        "fluid" => 1.0 - (1.0 - t).powi(3),
        "snappy" => 1.0 - (1.0 - t).powi(4),
        _ => 1.0,
    }
}

pub fn interpolate_slot(from: TaskbarSlot, to: TaskbarSlot, t: f64, style: &str) -> TaskbarSlot {
    if t >= 1.0 || style == "minimal" {
        return to;
    }
    let e = ease_progress(t, style);
    let max_avail = (to.free_right - to.free_left).max(120);
    let raw_w = from.width as f64 + (to.width - from.width) as f64 * e;
    let width = (raw_w.round() as i32).clamp(120, max_avail);

    // Keep right edge anchored cleanly inside [to.free_left, to.free_right] even during spring overshoot
    let raw_x = from.x as f64 + (to.x - from.x) as f64 * e;
    let max_x = (to.free_right - width).max(to.free_left);
    let x = (raw_x.round() as i32).clamp(to.free_left, max_x);

    let y = (from.y as f64 + (to.y - from.y) as f64 * t.clamp(0.0, 1.0)).round() as i32;
    let height = (from.height as f64 + (to.height - from.height) as f64 * t.clamp(0.0, 1.0)).round() as i32;

    TaskbarSlot {
        x,
        y,
        width,
        height,
        dpi: to.dpi,
        free_left: to.free_left,
        free_right: to.free_right,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alt_tab_and_shell_overlays_never_trigger_fullscreen_hide() {
        assert!(is_ignored_shell_overlay_class("MultitaskingViewFrame"));
        assert!(is_ignored_shell_overlay_class("TaskSwitcherWnd"));
        assert!(is_ignored_shell_overlay_class("Windows.UI.Core.CoreWindow"));
        assert!(is_ignored_shell_overlay_class("StartMenuSizingFrame"));
        assert!(is_ignored_shell_overlay_class("Shell_TrayWnd"));
        assert!(!is_ignored_shell_overlay_class("Chrome_WidgetWin_1"));

        assert!(is_ignored_shell_process("startmenuexperiencehost.exe"));
        assert!(is_ignored_shell_process("searchapp.exe"));
        assert!(is_ignored_shell_process("shellexperiencehost.exe"));
        assert!(is_ignored_shell_process("explorer.exe"));
        assert!(!is_ignored_shell_process("vlc.exe"));
    }

    #[test]
    fn bounce_interpolation_stays_within_taskbar_free_bounds() {
        let from = TaskbarSlot {
            x: 1100,
            y: 1042,
            width: 196,
            height: 36,
            dpi: 96,
            free_left: 700,
            free_right: 1296,
        };
        let to = TaskbarSlot {
            x: 700,
            y: 1042,
            width: 596,
            height: 36,
            dpi: 96,
            free_left: 700,
            free_right: 1296,
        };

        for step in 0..=20 {
            let t = step as f64 / 20.0;
            let s = interpolate_slot(from, to, t, "smooth-bounce");
            assert!(s.x >= to.free_left, "x={} escaped free_left", s.x);
            assert!(
                s.x + s.width <= to.free_right,
                "right={} escaped free_right",
                s.x + s.width
            );
        }
        assert_eq!(interpolate_slot(from, to, 1.0, "smooth-bounce"), to);
    }
}
