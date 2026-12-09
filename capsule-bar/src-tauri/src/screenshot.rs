use crate::clipboard::{fnv1a, write_rgba_png, write_rgba_to_clipboard_dib, ClipboardEntry};
use crate::storage::now_unix_ms;
use std::path::Path;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS,
    SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

pub fn capture_fullscreen(screenshots_dir: &Path) -> Result<ClipboardEntry, String> {
    let (vx, vy, vw, vh) = get_virtual_screen_bounds();
    capture_region(vx, vy, vw, vh, screenshots_dir, "Full")
}

pub fn get_virtual_screen_bounds() -> (i32, i32, i32, i32) {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        (x, y, w, h)
    }
}

pub fn capture_region(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    screenshots_dir: &Path,
    kind_label: &str,
) -> Result<ClipboardEntry, String> {
    if width < 4 || height < 4 {
        return Err("Area screenshot terlalu kecil".to_string());
    }

    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return Err("Gagal membaca layar utama".to_string());
        }

        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_invalid() {
            let _ = ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleDC gagal".to_string());
        }

        let bmp = CreateCompatibleBitmap(screen_dc, width, height);
        if bmp.is_invalid() {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleBitmap gagal".to_string());
        }

        let old_obj = SelectObject(mem_dc, bmp);
        let blt_res = BitBlt(
            mem_dc,
            0,
            0,
            width,
            height,
            screen_dc,
            x,
            y,
            SRCCOPY | CAPTUREBLT,
        );

        if blt_res.is_err() {
            let _ = SelectObject(mem_dc, old_obj);
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return Err("BitBlt layar gagal".to_string());
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // Top-down scanlines
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
        let lines = GetDIBits(
            mem_dc,
            bmp,
            0,
            height as u32,
            Some(rgba.as_mut_ptr() as *mut _),
            &mut bmi,
            DIB_RGB_COLORS,
        );

        let _ = SelectObject(mem_dc, old_obj);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);

        if lines == 0 {
            return Err("GetDIBits gagal membaca piksel".to_string());
        }

        // Convert BGRA -> RGBA in-place
        for px in rgba.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }

        let ts = now_unix_ms();
        let filename = format!("{}_{}.png", kind_label.to_lowercase(), ts);
        let path = screenshots_dir.join(filename);

        write_rgba_png(&path, width as u32, height as u32, &rgba)?;
        let _ = write_rgba_to_clipboard_dib(width as u32, height as u32, &rgba);

        let path_str = path.to_string_lossy().to_string();
        let hash = fnv1a(path_str.as_bytes());

        Ok(ClipboardEntry {
            id: format!("shot_{ts}"),
            kind: "screenshot".to_string(),
            preview: format!("{kind_label} ({width}x{height})"),
            text_value: None,
            image_path: Some(path_str),
            hash,
            created_at_ms: ts,
        })
    }
}
