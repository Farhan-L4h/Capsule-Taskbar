use crate::storage::now_unix_ms;
use png::Encoder;
use serde::Serialize;
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_RGB};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};

const CF_DIB_FMT: u32 = 8;
const CF_UNICODETEXT_FMT: u32 = 13;
const MAX_TEXT_BYTES: usize = 65_536;

static SELF_CLIPBOARD_GUARD_MS: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardEntry {
    pub id: String,
    pub kind: String, // "text" | "image" | "screenshot"
    pub preview: String,
    pub text_value: Option<String>,
    pub image_path: Option<String>,
    pub hash: u64,
    pub created_at_ms: u64,
}

pub struct ClipboardStore {
    pub items: VecDeque<ClipboardEntry>,
}

impl ClipboardStore {
    pub fn new() -> Self {
        Self {
            items: VecDeque::new(),
        }
    }

    pub fn push_entry(&mut self, entry: ClipboardEntry, max_items: usize) {
        if let Some(pos) = self.items.iter().position(|e| e.hash == entry.hash && e.kind == entry.kind) {
            self.items.remove(pos);
        }
        self.items.push_front(entry);
        while self.items.len() > max_items.max(5) {
            if let Some(removed) = self.items.pop_back() {
                if removed.kind == "image" {
                    if let Some(p) = removed.image_path {
                        let _ = fs::remove_file(p);
                    }
                }
            }
        }
    }

    pub fn remove_by_id(&mut self, id: &str) -> bool {
        if let Some(pos) = self.items.iter().position(|e| e.id == id) {
            if let Some(removed) = self.items.remove(pos) {
                if removed.kind == "image" {
                    if let Some(p) = removed.image_path {
                        let _ = fs::remove_file(p);
                    }
                }
            }
            return true;
        }
        false
    }

    pub fn clear(&mut self) {
        while let Some(removed) = self.items.pop_front() {
            if removed.kind == "image" {
                if let Some(p) = removed.image_path {
                    let _ = fs::remove_file(p);
                }
            }
        }
    }
}

pub fn mark_self_clipboard_write() {
    SELF_CLIPBOARD_GUARD_MS.store(now_unix_ms(), Ordering::Relaxed);
}

pub fn is_recent_self_write() -> bool {
    let last = SELF_CLIPBOARD_GUARD_MS.load(Ordering::Relaxed);
    now_unix_ms().saturating_sub(last) < 450
}

pub fn capture_current_clipboard(img_dir: &Path) -> Option<ClipboardEntry> {
    if is_recent_self_write() {
        return None;
    }

    unsafe {
        if !try_open_clipboard_with_retry() {
            return None;
        }

        let result = if IsClipboardFormatAvailable(CF_UNICODETEXT_FMT).is_ok() {
            read_clipboard_unicode_text()
        } else if IsClipboardFormatAvailable(CF_DIB_FMT).is_ok() {
            read_clipboard_dib_as_png(img_dir)
        } else {
            None
        };

        let _ = CloseClipboard();
        result
    }
}

unsafe fn try_open_clipboard_with_retry() -> bool {
    for _ in 0..4 {
        if OpenClipboard(None).is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(18));
    }
    false
}

unsafe fn read_clipboard_unicode_text() -> Option<ClipboardEntry> {
    let handle = GetClipboardData(CF_UNICODETEXT_FMT).ok()?;
    let hglobal = HGLOBAL(handle.0);
    let size_bytes = GlobalSize(hglobal);
    if size_bytes < 2 {
        return None;
    }
    let ptr = GlobalLock(hglobal) as *const u16;
    if ptr.is_null() {
        return None;
    }

    let max_u16 = (size_bytes / 2).min(MAX_TEXT_BYTES / 2);
    let slice = std::slice::from_raw_parts(ptr, max_u16);
    let nul_pos = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    let text = String::from_utf16_lossy(&slice[..nul_pos]);
    let _ = GlobalUnlock(hglobal);

    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    let single_line: String = trimmed
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let preview: String = if single_line.chars().count() > 42 {
        let head: String = single_line.chars().take(42).collect();
        format!("{head}...")
    } else {
        single_line
    };

    let hash = fnv1a(trimmed.as_bytes());
    let ts = now_unix_ms();

    Some(ClipboardEntry {
        id: format!("txt_{hash:x}_{}", ts % 100_000),
        kind: "text".to_string(),
        preview,
        text_value: Some(text),
        image_path: None,
        hash,
        created_at_ms: ts,
    })
}

unsafe fn read_clipboard_dib_as_png(img_dir: &Path) -> Option<ClipboardEntry> {
    let handle = GetClipboardData(CF_DIB_FMT).ok()?;
    let hglobal = HGLOBAL(handle.0);
    let total_size = GlobalSize(hglobal);
    let hdr_size = std::mem::size_of::<BITMAPINFOHEADER>();
    if total_size <= hdr_size {
        return None;
    }

    let base_ptr = GlobalLock(hglobal) as *const u8;
    if base_ptr.is_null() {
        return None;
    }

    let hdr = *(base_ptr as *const BITMAPINFOHEADER);
    let width = hdr.biWidth;
    let height_abs = hdr.biHeight.unsigned_abs() as i32;
    let bottom_up = hdr.biHeight > 0;
    let bpp = hdr.biBitCount;

    if width <= 0
        || height_abs <= 0
        || width > 8192
        || height_abs > 8192
        || (bpp != 32 && bpp != 24)
    {
        let _ = GlobalUnlock(hglobal);
        return None;
    }

    // BI_BITFIELDS (3) adds three 4-byte color masks after BITMAPINFOHEADER when biSize == 40
    let mask_bytes = if hdr.biCompression == 3 && hdr.biSize == 40 {
        12usize
    } else {
        0usize
    };
    let pixel_offset = (hdr.biSize as usize) + mask_bytes;
    let stride = (((width as usize * bpp as usize) + 31) / 32) * 4;
    let needed = pixel_offset.saturating_add(stride.saturating_mul(height_abs as usize));
    if total_size < needed {
        let _ = GlobalUnlock(hglobal);
        return None;
    }

    let pixels = std::slice::from_raw_parts(base_ptr.add(pixel_offset), stride * height_abs as usize);
    let mut rgba = vec![0u8; (width as usize) * (height_abs as usize) * 4];

    for y in 0..(height_abs as usize) {
        let src_y = if bottom_up {
            (height_abs as usize - 1) - y
        } else {
            y
        };
        let row = &pixels[src_y * stride..];
        let dst_row = &mut rgba[y * (width as usize) * 4..(y + 1) * (width as usize) * 4];

        if bpp == 32 {
            for x in 0..(width as usize) {
                let b = row[x * 4];
                let g = row[x * 4 + 1];
                let r = row[x * 4 + 2];
                let a = row[x * 4 + 3];
                dst_row[x * 4] = r;
                dst_row[x * 4 + 1] = g;
                dst_row[x * 4 + 2] = b;
                dst_row[x * 4 + 3] = if a == 0 { 255 } else { a };
            }
        } else {
            for x in 0..(width as usize) {
                dst_row[x * 4] = row[x * 3 + 2];
                dst_row[x * 4 + 1] = row[x * 3 + 1];
                dst_row[x * 4 + 2] = row[x * 3];
                dst_row[x * 4 + 3] = 255;
            }
        }
    }

    let _ = GlobalUnlock(hglobal);

    // Sample hash across pixel buffer for fast deduplication
    let step = (rgba.len() / 4096).max(1);
    let mut sampled = Vec::with_capacity(4120);
    sampled.extend_from_slice(&width.to_le_bytes());
    sampled.extend_from_slice(&height_abs.to_le_bytes());
    for idx in (0..rgba.len()).step_by(step) {
        sampled.push(rgba[idx]);
    }
    let hash = fnv1a(&sampled);
    let ts = now_unix_ms();
    let file_path = img_dir.join(format!("clip_{hash:x}.png"));

    write_rgba_png(&file_path, width as u32, height_abs as u32, &rgba).ok()?;

    Some(ClipboardEntry {
        id: format!("img_{hash:x}_{}", ts % 100_000),
        kind: "image".to_string(),
        preview: format!("Gambar ({width}x{height_abs})"),
        text_value: None,
        image_path: Some(file_path.to_string_lossy().to_string()),
        hash,
        created_at_ms: ts,
    })
}

pub fn write_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    let file = File::create(path).map_err(|e| e.to_string())?;
    let w = BufWriter::new(file);
    let mut encoder = Encoder::new(w, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn restore_entry_to_clipboard(entry: &ClipboardEntry) -> Result<(), String> {
    if let Some(txt) = &entry.text_value {
        return write_text_to_clipboard(txt);
    }
    if let Some(img_path) = &entry.image_path {
        return write_png_file_to_clipboard(Path::new(img_path));
    }
    Err("Item clipboard kosong".to_string())
}

pub fn write_text_to_clipboard(text: &str) -> Result<(), String> {
    mark_self_clipboard_write();
    unsafe {
        if !try_open_clipboard_with_retry() {
            return Err("Gagal membuka clipboard Windows".to_string());
        }
        let _ = EmptyClipboard();

        let mut wide: Vec<u16> = text.encode_utf16().collect();
        wide.push(0);
        let byte_len = wide.len() * 2;

        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            let _ = CloseClipboard();
            return Err("Alokasi memori clipboard gagal".to_string());
        };
        let dst = GlobalLock(hmem) as *mut u8;
        if dst.is_null() {
            let _ = CloseClipboard();
            return Err("GlobalLock gagal".to_string());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, dst, byte_len);
        let _ = GlobalUnlock(hmem);

        let set_res = SetClipboardData(CF_UNICODETEXT_FMT, HANDLE(hmem.0));
        let _ = CloseClipboard();
        set_res.map(|_| ()).map_err(|e| e.to_string())
    }
}

pub fn write_png_file_to_clipboard(path: &Path) -> Result<(), String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let decoder = png::Decoder::new(file);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let bytes = &buf[..info.buffer_size()];

    let mut rgba = Vec::with_capacity((info.width * info.height * 4) as usize);
    match info.color_type {
        png::ColorType::Rgba => rgba.extend_from_slice(bytes),
        png::ColorType::Rgb => {
            for px in bytes.chunks_exact(3) {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        _ => return Err("Format warna PNG belum didukung".to_string()),
    }

    write_rgba_to_clipboard_dib(info.width, info.height, &rgba)
}

pub fn write_rgba_to_clipboard_dib(width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    mark_self_clipboard_write();
    let hdr_size = std::mem::size_of::<BITMAPINFOHEADER>();
    let pixel_bytes = (width as usize) * (height as usize) * 4;
    let total = hdr_size + pixel_bytes;

    unsafe {
        if !try_open_clipboard_with_retry() {
            return Err("Gagal membuka clipboard Windows".to_string());
        }
        let _ = EmptyClipboard();

        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, total) else {
            let _ = CloseClipboard();
            return Err("GlobalAlloc DIB gagal".to_string());
        };
        let dst = GlobalLock(hmem) as *mut u8;
        if dst.is_null() {
            let _ = CloseClipboard();
            return Err("GlobalLock DIB gagal".to_string());
        }

        let hdr = BITMAPINFOHEADER {
            biSize: hdr_size as u32,
            biWidth: width as i32,
            biHeight: height as i32, // Bottom-up DIB for maximum app compatibility
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: pixel_bytes as u32,
            ..Default::default()
        };
        std::ptr::copy_nonoverlapping(&hdr as *const _ as *const u8, dst, hdr_size);

        let dst_pixels = std::slice::from_raw_parts_mut(dst.add(hdr_size), pixel_bytes);
        let row_bytes = (width as usize) * 4;
        for y in 0..(height as usize) {
            let src_y = (height as usize - 1) - y;
            let src_row = &rgba[src_y * row_bytes..(src_y + 1) * row_bytes];
            let dst_row = &mut dst_pixels[y * row_bytes..(y + 1) * row_bytes];
            for x in 0..(width as usize) {
                dst_row[x * 4] = src_row[x * 4 + 2];
                dst_row[x * 4 + 1] = src_row[x * 4 + 1];
                dst_row[x * 4 + 2] = src_row[x * 4];
                dst_row[x * 4 + 3] = src_row[x * 4 + 3];
            }
        }

        let _ = GlobalUnlock(hmem);
        let res = SetClipboardData(CF_DIB_FMT, HANDLE(hmem.0));
        let _ = CloseClipboard();
        res.map(|_| ()).map_err(|e| e.to_string())
    }
}

pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}
