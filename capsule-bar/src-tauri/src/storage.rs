use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ShelfItem {
    pub id: String,
    pub name: String,
    pub path: String,
    pub extension: String,
    pub size_bytes: u64,
    pub is_dir: bool,
    pub permanent: bool,
    pub added_at_ms: u64,
    pub exists: bool,
}

fn def_true() -> bool {
    true
}
fn def_min_w() -> u32 {
    240
}
fn def_pref_w() -> u32 {
    440
}
fn def_max_w() -> u32 {
    620
}
fn def_height() -> u32 {
    36
}
fn def_radius() -> u32 {
    20
}
fn def_font_px() -> u32 {
    12
}
fn def_spec_w() -> u32 {
    64
}
fn def_spec_bars() -> u32 {
    16
}
fn def_spec_style() -> String {
    "bars".to_string()
}
fn def_opacity() -> u32 {
    98
}
fn def_accent() -> String {
    "#8ec5ff".to_string()
}
fn def_mode() -> String {
    "music".to_string()
}
fn def_theme() -> String {
    "m3-dark".to_string()
}
fn def_max_clip() -> usize {
    25
}
fn def_compact_w() -> u32 {
    196
}
fn def_anim_style() -> String {
    "smooth-bounce".to_string()
}
fn def_lyric_anim_style() -> String {
    "expressive".to_string()
}
fn def_blur_style() -> String {
    "none".to_string()
}
fn def_blur_px() -> u32 {
    12
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default = "def_true")]
    pub auto_width: bool,
    #[serde(default = "def_true")]
    pub auto_compact_idle: bool,
    #[serde(default = "def_compact_w")]
    pub compact_width_dip: u32,
    #[serde(default = "def_anim_style")]
    pub animation_style: String,
    #[serde(default = "def_lyric_anim_style")]
    pub lyric_animation_style: String,
    #[serde(default = "def_blur_style")]
    pub blur_style: String,
    #[serde(default = "def_blur_px")]
    pub blur_px: u32,
    #[serde(default)]
    pub background_color: String,
    #[serde(default)]
    pub text_color: String,
    #[serde(default)]
    pub border_color: String,
    #[serde(default = "def_min_w")]
    pub min_width_dip: u32,
    #[serde(default = "def_pref_w")]
    pub preferred_width_dip: u32,
    #[serde(default = "def_max_w")]
    pub max_width_dip: u32,
    #[serde(default = "def_height")]
    pub capsule_height_dip: u32,
    #[serde(default = "def_radius")]
    pub corner_radius_px: u32,
    #[serde(default = "def_font_px")]
    pub font_size_px: u32,
    #[serde(default = "def_spec_w")]
    pub spectrum_width_px: u32,
    #[serde(default = "def_spec_bars")]
    pub spectrum_bars: u32,
    #[serde(default = "def_spec_style")]
    pub spectrum_style: String,
    #[serde(default = "def_true")]
    pub show_spectrum: bool,
    #[serde(default = "def_true")]
    pub show_media_controls: bool,
    #[serde(default = "def_true")]
    pub animate_lyrics: bool,
    #[serde(default = "def_opacity")]
    pub opacity_percent: u32,
    #[serde(default = "def_accent")]
    pub accent_color: String,
    #[serde(default = "def_mode")]
    pub active_mode: String,
    #[serde(default = "def_theme")]
    pub theme: String,
    #[serde(default = "def_true")]
    pub hide_on_fullscreen: bool,
    #[serde(default = "def_max_clip")]
    pub max_clipboard_items: usize,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default)]
    pub permanent_shelf: Vec<ShelfItem>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            auto_width: true,
            auto_compact_idle: true,
            compact_width_dip: 196,
            animation_style: "smooth-bounce".to_string(),
            lyric_animation_style: "expressive".to_string(),
            blur_style: "none".to_string(),
            blur_px: 12,
            background_color: String::new(),
            text_color: String::new(),
            border_color: String::new(),
            min_width_dip: 240,
            preferred_width_dip: 440,
            max_width_dip: 620,
            capsule_height_dip: 36,
            corner_radius_px: 20,
            font_size_px: 12,
            spectrum_width_px: 64,
            spectrum_bars: 16,
            spectrum_style: "bars".to_string(),
            show_spectrum: true,
            show_media_controls: true,
            animate_lyrics: true,
            opacity_percent: 98,
            accent_color: "#8ec5ff".to_string(),
            active_mode: "music".to_string(),
            theme: "m3-dark".to_string(),
            hide_on_fullscreen: true,
            max_clipboard_items: 25,
            autostart: false,
            permanent_shelf: Vec::new(),
        }
    }
}

pub struct AppPaths {
    pub root: PathBuf,
    pub settings_file: PathBuf,
    pub screenshots_dir: PathBuf,
    pub clipboard_img_dir: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> Self {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let root = base.join("CapsuleTaskbar");
        let screenshots_dir = root.join("screenshots");
        let clipboard_img_dir = root.join("clipboard_img");
        let settings_file = root.join("settings.json");

        let _ = fs::create_dir_all(&screenshots_dir);
        let _ = fs::create_dir_all(&clipboard_img_dir);

        Self {
            root,
            settings_file,
            screenshots_dir,
            clipboard_img_dir,
        }
    }
}

pub fn load_settings(paths: &AppPaths) -> AppSettings {
    match fs::read_to_string(&paths.settings_file) {
        Ok(raw) => serde_json::from_str::<AppSettings>(&raw)
            .map(sanitize_settings)
            .unwrap_or_default(),
        Err(_) => AppSettings::default(),
    }
}

pub fn save_settings_atomic(paths: &AppPaths, settings: &AppSettings) -> Result<(), String> {
    let clean = sanitize_settings(settings.clone());
    let json = serde_json::to_string_pretty(&clean).map_err(|e| e.to_string())?;
    let tmp_path = paths.settings_file.with_extension("json.tmp");
    fs::write(&tmp_path, json).map_err(|e| e.to_string())?;
    fs::rename(&tmp_path, &paths.settings_file).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn sanitize_settings(mut s: AppSettings) -> AppSettings {
    s.min_width_dip = s.min_width_dip.clamp(200, 520);
    s.max_width_dip = s.max_width_dip.clamp(260, 1400);
    s.preferred_width_dip = s.preferred_width_dip.clamp(220, 1200);
    s.compact_width_dip = s.compact_width_dip.clamp(150, 320);
    s.animation_style = match s.animation_style.as_str() {
        "fluid" | "snappy" | "minimal" => s.animation_style,
        _ => "smooth-bounce".to_string(),
    };
    s.lyric_animation_style = match s.lyric_animation_style.as_str() {
        "smooth" | "bounce" | "fade" | "glide" | "none" => s.lyric_animation_style,
        _ => "expressive".to_string(),
    };
    s.blur_style = match s.blur_style.as_str() {
        "blur" | "acrylic" => s.blur_style,
        _ => "none".to_string(),
    };
    s.blur_px = s.blur_px.clamp(0, 24);
    if !s.background_color.is_empty() && !is_valid_hex_color(&s.background_color) {
        s.background_color.clear();
    }
    if !s.text_color.is_empty() && !is_valid_hex_color(&s.text_color) {
        s.text_color.clear();
    }
    if !s.border_color.is_empty() && !is_valid_hex_color(&s.border_color) {
        s.border_color.clear();
    }
    s.capsule_height_dip = s.capsule_height_dip.clamp(26, 44);
    s.corner_radius_px = s.corner_radius_px.clamp(4, 24);
    s.font_size_px = s.font_size_px.clamp(10, 15);
    s.spectrum_width_px = s.spectrum_width_px.clamp(36, 128);
    s.spectrum_bars = s.spectrum_bars.clamp(8, 24);
    s.spectrum_style = match s.spectrum_style.as_str() {
        "equalizer" | "wave" | "mirror-wave" | "dots" => s.spectrum_style,
        _ => "bars".to_string(),
    };
    s.opacity_percent = s.opacity_percent.clamp(65, 100);
    s.max_clipboard_items = s.max_clipboard_items.clamp(5, 80);

    if !is_valid_hex_color(&s.accent_color) {
        s.accent_color = "#8ec5ff".to_string();
    }
    if !matches!(s.active_mode.as_str(), "music" | "shelf" | "utility") {
        s.active_mode = "music".to_string();
    }
    s.theme = match s.theme.as_str() {
        "m3-light" | "waybar-light" => "m3-light".to_string(),
        _ => "m3-dark".to_string(),
    };
    for item in &mut s.permanent_shelf {
        item.permanent = true;
        item.exists = Path::new(&item.path).exists();
    }
    s
}

fn is_valid_hex_color(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
