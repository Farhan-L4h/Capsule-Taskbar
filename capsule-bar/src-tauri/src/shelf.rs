use crate::storage::{now_unix_ms, ShelfItem};
use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::fs;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::rc::Rc;
use windows::Win32::Foundation::{
    BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, HWND, LPARAM, POINTL,
    S_OK,
};
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx, IDataObject};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, IDropTarget, IDropTarget_Impl, OleInitialize,
    OleUninitialize, RegisterDragDrop, RevokeDragDrop, DROPEFFECT, DROPEFFECT_COPY,
    DROPEFFECT_LINK, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, ILCreateFromPathW, ILFree, IShellItemArray,
    SHCreateShellItemArrayFromDataObject, SHCreateShellItemArrayFromIDLists, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetWindowThreadProcessId};
use windows_core::{implement, HRESULT, PCWSTR};

pub fn build_shelf_item(path_str: &str, permanent: bool) -> Option<ShelfItem> {
    let p = Path::new(path_str);
    if !p.exists() {
        return None;
    }
    let meta = fs::metadata(p).ok()?;
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path_str.to_string());
    let extension = if meta.is_dir() {
        "DIR".to_string()
    } else {
        p.extension()
            .map(|e| e.to_string_lossy().to_uppercase())
            .unwrap_or_default()
    };
    let canonical = fs::canonicalize(p)
        .map(|cp| strip_verbatim_prefix(&cp.to_string_lossy()))
        .unwrap_or_else(|_| path_str.to_string());

    let id = format!("{:x}_{}", fnv1a_64(canonical.as_bytes()), now_unix_ms() % 100_000);

    Some(ShelfItem {
        id,
        name,
        path: canonical,
        extension,
        size_bytes: if meta.is_dir() { 0 } else { meta.len() },
        is_dir: meta.is_dir(),
        permanent,
        added_at_ms: now_unix_ms(),
        exists: true,
    })
}

fn strip_verbatim_prefix(s: &str) -> String {
    s.strip_prefix(r"\\?\").unwrap_or(s).to_string()
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[implement(IDropSource)]
struct NativeShellDropSource;

impl IDropSource_Impl for NativeShellDropSource_Impl {
    fn QueryContinueDrag(
        &self,
        fescapepressed: windows::Win32::Foundation::BOOL,
        grfkeystate: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS,
    ) -> HRESULT {
        if fescapepressed.as_bool() {
            return DRAGDROP_S_CANCEL;
        }
        if (grfkeystate.0 & MK_LBUTTON.0) == 0 {
            return DRAGDROP_S_DROP;
        }
        S_OK
    }

    fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Starts a genuine Windows Explorer shell drag-and-drop operation (`DoDragDrop`)
/// using `SHCreateShellItemArrayFromIDLists` + `BHID_DataObject`.
/// Must be called on the main UI (STA) thread while the mouse button is pressed.
pub fn start_native_shell_drag(paths: &[String]) -> Result<bool, String> {
    let valid_paths: Vec<&String> = paths
        .iter()
        .filter(|p| Path::new(p.as_str()).exists())
        .collect();
    if valid_paths.is_empty() {
        return Err("File tidak ditemukan di disk".to_string());
    }

    unsafe {
        let ole_init = OleInitialize(None);
        let should_uninit = ole_init.is_ok();

        let mut pidls: Vec<*const ITEMIDLIST> = Vec::with_capacity(valid_paths.len());
        let mut owned_pidls: Vec<*mut ITEMIDLIST> = Vec::with_capacity(valid_paths.len());

        for p in valid_paths {
            let mut wide: Vec<u16> = p.encode_utf16().collect();
            wide.push(0);
            let pidl = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
            if !pidl.is_null() {
                pidls.push(pidl as *const ITEMIDLIST);
                owned_pidls.push(pidl);
            }
        }

        if pidls.is_empty() {
            if should_uninit {
                OleUninitialize();
            }
            return Err("Gagal membuat Shell IDList untuk file".to_string());
        }

        let array_res: Result<IShellItemArray, _> =
            SHCreateShellItemArrayFromIDLists(&pidls);

        for raw_pidl in owned_pidls {
            ILFree(Some(raw_pidl as *const ITEMIDLIST));
        }

        let shell_array = match array_res {
            Ok(arr) => arr,
            Err(e) => {
                if should_uninit {
                    OleUninitialize();
                }
                return Err(format!("SHCreateShellItemArrayFromIDLists gagal: {e}"));
            }
        };

        let data_obj: IDataObject =
            match shell_array.BindToHandler(None::<&IBindCtx>, &BHID_DataObject) {
            Ok(obj) => obj,
            Err(e) => {
                if should_uninit {
                    OleUninitialize();
                }
                return Err(format!("BindToHandler BHID_DataObject gagal: {e}"));
            }
        };

        let drop_source: IDropSource = NativeShellDropSource.into();
        let mut effect = DROPEFFECT::default();
        let hr = DoDragDrop(
            &data_obj,
            &drop_source,
            DROPEFFECT_COPY | DROPEFFECT_LINK,
            &mut effect,
        );

        if should_uninit {
            OleUninitialize();
        }

        Ok(hr == DRAGDROP_S_DROP && effect.0 != 0)
    }
}

#[derive(Debug, Clone)]
pub enum InboundDropSignal {
    HoverEnter,
    HoverLeave,
    Dropped(Vec<String>),
}

thread_local! {
    static REGISTERED_DROP_TARGETS: RefCell<Vec<(isize, IDropTarget)>> = const { RefCell::new(Vec::new()) };
}

#[implement(IDropTarget)]
struct CapsuleOleDropTarget {
    callback: Rc<dyn Fn(InboundDropSignal)>,
    has_valid_files: Cell<bool>,
}

impl CapsuleOleDropTarget {
    unsafe fn extract_paths(data_obj: Option<&IDataObject>) -> Vec<String> {
        let mut out = Vec::new();
        let Some(obj) = data_obj else {
            return out;
        };

        // SHCreateShellItemArrayFromDataObject natively decodes CF_HDROP, Shell IDList Arrays,
        // and long paths (> MAX_PATH) directly via shell32.dll.
        if let Ok(items) = SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(obj) {
            let count = items.GetCount().unwrap_or(0);
            for i in 0..count {
                if let Ok(item) = items.GetItemAt(i) {
                    if let Ok(pwstr) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                        let slice = pwstr.as_wide();
                        let path_str = OsString::from_wide(slice).to_string_lossy().to_string();
                        if !path_str.is_empty() {
                            out.push(path_str);
                        }
                        CoTaskMemFree(Some(pwstr.0 as *const _));
                    }
                }
            }
        }

        out
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for CapsuleOleDropTarget_Impl {
    fn DragEnter(
        &self,
        pdataobj: Option<&IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows_core::Result<()> {
        let paths = unsafe { CapsuleOleDropTarget::extract_paths(pdataobj) };
        let valid = !paths.is_empty();
        self.has_valid_files.set(valid);
        unsafe {
            *pdweffect = if valid { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
        }
        if valid {
            (self.callback)(InboundDropSignal::HoverEnter);
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows_core::Result<()> {
        unsafe {
            *pdweffect = if self.has_valid_files.get() {
                DROPEFFECT_COPY
            } else {
                DROPEFFECT_NONE
            };
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows_core::Result<()> {
        if self.has_valid_files.replace(false) {
            (self.callback)(InboundDropSignal::HoverLeave);
        }
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: Option<&IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows_core::Result<()> {
        let was_valid = self.has_valid_files.replace(false);
        let paths = unsafe { CapsuleOleDropTarget::extract_paths(pdataobj) };
        if was_valid && !paths.is_empty() {
            unsafe {
                *pdweffect = DROPEFFECT_COPY;
            }
            (self.callback)(InboundDropSignal::Dropped(paths));
        } else {
            unsafe {
                *pdweffect = DROPEFFECT_NONE;
            }
            (self.callback)(InboundDropSignal::HoverLeave);
        }
        Ok(())
    }
}

/// Registers our native OLE IDropTarget on the capsule top-level HWND and every
/// same-thread child HWND (e.g. WRY_WEBVIEW), replacing stale/missing targets caused
/// by `visible: false` at startup while WebView2's `SetAllowExternalDrop(false)`
/// bubbles OLE hit-testing straight up to these HWNDs.
/// Must be called on the main UI STA thread.
pub fn register_capsule_ole_drop_targets<F>(capsule_hwnd_raw: isize, handler: F)
where
    F: Fn(InboundDropSignal) + 'static,
{
    if capsule_hwnd_raw == 0 {
        return;
    }
    let cb: Rc<dyn Fn(InboundDropSignal)> = Rc::new(handler);
    unsafe {
        let _ = OleInitialize(None);
        let cur_tid = GetCurrentThreadId();
        let root = HWND(capsule_hwnd_raw as *mut _);

        let mut candidates = vec![root];
        unsafe extern "system" fn collect_children(child: HWND, lparam: LPARAM) -> BOOL {
            let list = &mut *(lparam.0 as *mut Vec<HWND>);
            list.push(child);
            BOOL(1)
        }
        let _ = EnumChildWindows(
            root,
            Some(collect_children),
            LPARAM(&mut candidates as *mut _ as isize),
        );

        REGISTERED_DROP_TARGETS.with(|slot| {
            let mut registered = slot.borrow_mut();
            for hwnd in candidates {
                let raw = hwnd.0 as isize;
                if registered.iter().any(|(h, _)| *h == raw) {
                    continue;
                }
                let win_tid = GetWindowThreadProcessId(hwnd, None);
                if win_tid != cur_tid {
                    continue;
                }
                let _ = RevokeDragDrop(hwnd);
                let target: IDropTarget = CapsuleOleDropTarget {
                    callback: cb.clone(),
                    has_valid_files: Cell::new(false),
                }
                .into();
                if RegisterDragDrop(hwnd, &target).is_ok() {
                    registered.push((raw, target));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
    };

    #[test]
    fn ole_drop_target_registers_cleanly_on_sta_window() {
        unsafe {
            let _ = OleInitialize(None);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("drop_test"),
                WS_POPUP,
                0,
                0,
                80,
                30,
                None,
                None,
                None,
                None,
            )
            .expect("CreateWindowExW");
            assert!(!hwnd.0.is_null());

            register_capsule_ole_drop_targets(hwnd.0 as isize, |_| {});

            let count = REGISTERED_DROP_TARGETS.with(|s| {
                s.borrow()
                    .iter()
                    .filter(|(h, _)| *h == hwnd.0 as isize)
                    .count()
            });
            assert_eq!(count, 1, "Expected CapsuleOleDropTarget registered on HWND");

            let _ = RevokeDragDrop(hwnd);
            let _ = DestroyWindow(hwnd);
        }
    }
}
