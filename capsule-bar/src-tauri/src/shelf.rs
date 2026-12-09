use crate::storage::{now_unix_ms, ShelfItem};
use std::fs;
use std::path::Path;
use windows::Win32::Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, S_OK};
use windows::Win32::System::Com::{IBindCtx, IDataObject};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, OleUninitialize, DROPEFFECT,
    DROPEFFECT_COPY, DROPEFFECT_LINK,
};
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, ILCreateFromPathW, ILFree, IShellItemArray,
    SHCreateShellItemArrayFromIDLists,
};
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
