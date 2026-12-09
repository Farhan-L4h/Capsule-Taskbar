use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};
use tokio::sync::Notify;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
};

const WINRT_EPOCH_OFFSET_100NS: i64 = 116_444_736_000_000_000;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MediaUiPayload {
    pub has_session: bool,
    pub is_playing: bool,
    pub title: String,
    pub artist: String,
    pub lyric_line: String,
    pub lyric_status: String, // "synced" | "plain" | "instrumental" | "searching" | "not_found" | "idle"
}

impl Default for MediaUiPayload {
    fn default() -> Self {
        Self {
            has_session: false,
            is_playing: false,
            title: String::new(),
            artist: String::new(),
            lyric_line: String::new(),
            lyric_status: "idle".to_string(),
        }
    }
}

#[derive(Debug, Clone)]
struct TimedLyricLine {
    at_ms: Option<u64>,
    text: String,
}

#[derive(Debug, Clone)]
enum CachedLyrics {
    Synced(Vec<TimedLyricLine>),
    Plain(String),
    Instrumental,
    NotFound,
}

struct LyricsCache {
    map: HashMap<String, CachedLyrics>,
    order: VecDeque<String>,
}

impl LyricsCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&self, key: &str) -> Option<CachedLyrics> {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: String, val: CachedLyrics) {
        if !self.map.contains_key(&key) {
            while self.order.len() >= 64 {
                if let Some(old) = self.order.pop_front() {
                    self.map.remove(&old);
                }
            }
            self.order.push_back(key.clone());
        }
        self.map.insert(key, val);
    }
}

#[derive(Debug, Clone)]
struct TrackMeta {
    title: String,
    artist: String,
    album: String,
    duration_secs: u64,
    position_ms: u64,
    is_playing: bool,
}

impl TrackMeta {
    fn cache_key(&self) -> String {
        format!(
            "{}|{}|{}",
            self.title.trim().to_lowercase(),
            self.artist.trim().to_lowercase(),
            self.duration_secs
        )
    }
}

pub fn spawn_media_lyrics_worker(
    app: AppHandle,
    active_flag: Arc<AtomicBool>,
    media_playing: Arc<AtomicBool>,
    reposition_notify: Arc<Notify>,
) {
    let cache = Arc::new(Mutex::new(LyricsCache::new()));
    let inflight_key = Arc::new(Mutex::new(String::new()));

    std::thread::Builder::new()
        .name("gsmtc-lyrics".to_string())
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(7))
                .user_agent("CapsuleTaskbar/0.1 (Windows 10 Taskbar Lyrics)")
                .build()
                .ok();
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok();

            let mut last_emitted: Option<MediaUiPayload> = None;
            let mut cached_manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;

            loop {
                if !active_flag.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(350));
                    continue;
                }

                if cached_manager.is_none() {
                    cached_manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                        .ok()
                        .and_then(|op| op.get().ok());
                }

                let payload = match cached_manager.as_ref().and_then(read_active_track_meta_from) {
                    None => MediaUiPayload::default(),
                    Some(meta) => {
                        let key = meta.cache_key();
                        let cached = cache.lock().ok().and_then(|c| c.get(&key));

                        let resolved = match cached {
                            Some(c) => Some(c),
                            None => {
                                let should_fetch = inflight_key
                                    .lock()
                                    .map(|mut k| {
                                        if *k != key {
                                            *k = key.clone();
                                            true
                                        } else {
                                            false
                                        }
                                    })
                                    .unwrap_or(false);

                                if should_fetch {
                                    // Emit immediate searching state before network lookup
                                    let searching = MediaUiPayload {
                                        has_session: true,
                                        is_playing: meta.is_playing,
                                        title: meta.title.clone(),
                                        artist: meta.artist.clone(),
                                        lyric_line: format_track_fallback(&meta),
                                        lyric_status: "searching".to_string(),
                                    };
                                    let now_playing = searching.has_session && searching.is_playing;
                                    if media_playing.swap(now_playing, Ordering::Relaxed) != now_playing {
                                        reposition_notify.notify_one();
                                    }
                                    if last_emitted.as_ref() != Some(&searching) {
                                        let _ = app.emit_to("capsule", "media-state", &searching);
                                        last_emitted = Some(searching);
                                    }

                                    if let (Some(http), Some(runtime)) = (&client, &rt) {
                                        if let Some(res) =
                                            runtime.block_on(fetch_lrclib_lyrics(http, &meta))
                                        {
                                            if let Ok(mut c) = cache.lock() {
                                                c.insert(key.clone(), res.clone());
                                            }
                                            if let Ok(mut k) = inflight_key.lock() {
                                                k.clear();
                                            }
                                            Some(res)
                                        } else {
                                            // Transient network error: do not cache failure
                                            if let Ok(mut k) = inflight_key.lock() {
                                                k.clear();
                                            }
                                            None
                                        }
                                    } else {
                                        None
                                    }
                                } else {
                                    None
                                }
                            }
                        };

                        build_payload_for_track(&meta, resolved.as_ref())
                    }
                };

                let now_playing = payload.has_session && payload.is_playing;
                if media_playing.swap(now_playing, Ordering::Relaxed) != now_playing {
                    reposition_notify.notify_one();
                }
                let sleep_ms = if payload.is_playing { 200 } else { 750 };
                if last_emitted.as_ref() != Some(&payload) {
                    let _ = app.emit_to("capsule", "media-state", &payload);
                    last_emitted = Some(payload);
                }

                std::thread::sleep(Duration::from_millis(sleep_ms));
            }

            #[allow(unreachable_code)]
            CoUninitialize();
        })
        .ok();
}

pub fn trigger_media_action(action: &str) -> Result<(), String> {
    let succeeded = (|| -> Option<bool> {
        let session = get_best_session()?;
        let op = match action {
            "prev" => session.TrySkipPreviousAsync().ok()?,
            "next" => session.TrySkipNextAsync().ok()?,
            _ => session.TryTogglePlayPauseAsync().ok()?,
        };
        op.get().ok()
    })()
    .unwrap_or(false);

    if !succeeded {
        let vk = match action {
            "prev" => VK_MEDIA_PREV_TRACK,
            "next" => VK_MEDIA_NEXT_TRACK,
            _ => VK_MEDIA_PLAY_PAUSE,
        };
        send_media_key_fallback(vk);
    }
    Ok(())
}

fn send_media_key_fallback(vk: VIRTUAL_KEY) {
    unsafe {
        let inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        ..Default::default()
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        dwFlags: KEYEVENTF_KEYUP,
                        ..Default::default()
                    },
                },
            },
        ];
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

fn get_best_session_from(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
) -> Option<GlobalSystemMediaTransportControlsSession> {
    let sessions = manager.GetSessions().ok()?;
    let count = sessions.Size().ok().unwrap_or(0);

    for i in 0..count {
        if let Ok(s) = sessions.GetAt(i) {
            if let Ok(info) = s.GetPlaybackInfo() {
                if info.PlaybackStatus().ok()
                    == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                {
                    return Some(s);
                }
            }
        }
    }

    if let Ok(curr) = manager.GetCurrentSession() {
        return Some(curr);
    }
    if count > 0 {
        return sessions.GetAt(0).ok();
    }
    None
}

fn get_best_session() -> Option<GlobalSystemMediaTransportControlsSession> {
    let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .ok()?
        .get()
        .ok()?;
    get_best_session_from(&manager)
}

fn read_active_track_meta_from(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
) -> Option<TrackMeta> {
    let session = get_best_session_from(manager)?;
    let props = session.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    let title = props.Title().ok()?.to_string().trim().to_string();
    if title.is_empty() {
        return None;
    }
    let artist = props
        .Artist()
        .map(|s| s.to_string().trim().to_string())
        .unwrap_or_default();
    let album = props
        .AlbumTitle()
        .map(|s| s.to_string().trim().to_string())
        .unwrap_or_default();

    let playback = session.GetPlaybackInfo().ok()?;
    let is_playing = playback.PlaybackStatus().ok()
        == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);

    let mut position_ms: u64 = 0;
    let mut duration_secs: u64 = 0;

    if let Ok(tl) = session.GetTimelineProperties() {
        let start_100ns = tl.StartTime().map(|t| t.Duration).unwrap_or(0);
        let end_100ns = tl.EndTime().map(|t| t.Duration).unwrap_or(0);
        if end_100ns > start_100ns {
            duration_secs = ((end_100ns - start_100ns) / 10_000_000) as u64;
        }

        let mut pos_100ns = tl.Position().map(|t| t.Duration).unwrap_or(0).max(0);
        if is_playing {
            if let Ok(updated) = tl.LastUpdatedTime() {
                if updated.UniversalTime > 0 {
                    let now_ticks = current_winrt_ticks();
                    let delta = (now_ticks - updated.UniversalTime).clamp(0, 300_000_000);
                    pos_100ns += delta;
                }
            }
        }
        position_ms = (pos_100ns / 10_000).max(0) as u64;
    }

    Some(TrackMeta {
        title,
        artist,
        album,
        duration_secs,
        position_ms,
        is_playing,
    })
}

fn current_winrt_ticks() -> i64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    (nanos / 100) + WINRT_EPOCH_OFFSET_100NS
}

fn format_track_fallback(meta: &TrackMeta) -> String {
    if meta.artist.is_empty() {
        meta.title.clone()
    } else {
        format!("{} - {}", meta.title, meta.artist)
    }
}

fn build_payload_for_track(meta: &TrackMeta, lyrics: Option<&CachedLyrics>) -> MediaUiPayload {
    let fallback = format_track_fallback(meta);
    let (lyric_line, lyric_status) = match lyrics {
        Some(CachedLyrics::Synced(lines)) => {
            let mut active_text: Option<&str> = None;
            for line in lines {
                if let Some(at) = line.at_ms {
                    if at <= meta.position_ms + 180 {
                        active_text = Some(line.text.as_str());
                    } else {
                        break;
                    }
                }
            }
            let chosen = active_text
                .filter(|t| !t.trim().is_empty())
                .unwrap_or(fallback.as_str())
                .to_string();
            (chosen, "synced".to_string())
        }
        Some(CachedLyrics::Plain(first_line)) => (
            if first_line.is_empty() {
                fallback
            } else {
                format!("{} ({})", fallback, first_line)
            },
            "plain".to_string(),
        ),
        Some(CachedLyrics::Instrumental) => {
            (format!("{} [Instrumental]", fallback), "instrumental".to_string())
        }
        Some(CachedLyrics::NotFound) => (fallback, "not_found".to_string()),
        None => (fallback, "idle".to_string()),
    };

    MediaUiPayload {
        has_session: true,
        is_playing: meta.is_playing,
        title: meta.title.clone(),
        artist: meta.artist.clone(),
        lyric_line,
        lyric_status,
    }
}

fn clean_media_query(raw: &str, is_artist: bool) -> String {
    let mut s = raw.trim().to_string();
    if is_artist {
        for suffix in [" - Topic", " – Topic", " VEVO", "VEVO"] {
            if let Some(stripped) = s.strip_suffix(suffix) {
                s = stripped.trim().to_string();
            }
        }
        return s;
    }

    // Remove common YouTube/Spotify bracketed noise tags that break LRCLIB matching
    let lower_noise = [
        "(official music video)",
        "(official video)",
        "(official audio)",
        "(official lyric video)",
        "(lyric video)",
        "(lyrics)",
        "[official music video]",
        "[official video]",
        "[official audio]",
        "[lyrics]",
        "(audio)",
        "(hd)",
        "(4k)",
    ];
    loop {
        let lower = s.to_lowercase();
        let mut changed = false;
        for tag in &lower_noise {
            if let Some(pos) = lower.find(tag) {
                s.replace_range(pos..pos + tag.len(), "");
                s = s.trim().to_string();
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }
    s
}

async fn fetch_lrclib_lyrics(client: &reqwest::Client, meta: &TrackMeta) -> Option<CachedLyrics> {
    let clean_title = clean_media_query(&meta.title, false);
    let clean_artist = clean_media_query(&meta.artist, true);

    let mut url = format!(
        "https://lrclib.net/api/get?track_name={}&artist_name={}",
        urlencoding::encode(&clean_title),
        urlencoding::encode(&clean_artist)
    );
    if !meta.album.is_empty() {
        url.push_str(&format!("&album_name={}", urlencoding::encode(&meta.album)));
    }
    if meta.duration_secs > 0 {
        url.push_str(&format!("&duration={}", meta.duration_secs));
    }

    if let Ok(resp) = client.get(&url).send().await {
        if resp.status().is_success() {
            if let Ok(val) = resp.json::<serde_json::Value>().await {
                if let Some(parsed) = parse_lrclib_record(&val) {
                    return Some(parsed);
                }
            }
        } else if resp.status().as_u16() != 404 {
            return None;
        }
    } else {
        return None;
    }

    // Fallback search 1: structured track + cleaned artist
    let mut items: Vec<serde_json::Value> = Vec::new();
    let search_url = format!(
        "https://lrclib.net/api/search?track_name={}&artist_name={}",
        urlencoding::encode(&clean_title),
        urlencoding::encode(&clean_artist)
    );
    if let Ok(resp) = client.get(&search_url).send().await {
        if resp.status().is_success() {
            if let Ok(arr) = resp.json::<Vec<serde_json::Value>>().await {
                items = arr;
            }
        }
    }

    // Fallback search 2: free-text q search (handles YouTube titles like "Artist - Song")
    if items.is_empty() {
        let combined = if clean_artist.is_empty() {
            clean_title.clone()
        } else {
            format!("{clean_title} {clean_artist}")
        };
        let q_url = format!(
            "https://lrclib.net/api/search?q={}",
            urlencoding::encode(&combined)
        );
        if let Ok(resp) = client.get(&q_url).send().await {
            if resp.status().is_success() {
                if let Ok(arr) = resp.json::<Vec<serde_json::Value>>().await {
                    items = arr;
                }
            }
        }
    }

    if items.is_empty() {
        return Some(CachedLyrics::NotFound);
    }

    // Prefer a record with syncedLyrics and closest duration
    let best = items
        .iter()
        .min_by_key(|item| {
            let has_synced = item
                .get("syncedLyrics")
                .and_then(|v| v.as_str())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            let dur = item
                .get("duration")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0)
                .round() as i64;
            let diff = if meta.duration_secs > 0 && dur > 0 {
                (dur - meta.duration_secs as i64).abs()
            } else {
                30
            };
            (if has_synced { 0 } else { 1 }, diff)
        })?;

    Some(parse_lrclib_record(best).unwrap_or(CachedLyrics::NotFound))
}

fn parse_lrclib_record(val: &serde_json::Value) -> Option<CachedLyrics> {
    if val
        .get("instrumental")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return Some(CachedLyrics::Instrumental);
    }

    if let Some(synced) = val.get("syncedLyrics").and_then(|v| v.as_str()) {
        let lines = parse_lrc_lines(synced);
        if !lines.is_empty() {
            return Some(CachedLyrics::Synced(lines));
        }
    }

    if let Some(plain) = val.get("plainLyrics").and_then(|v| v.as_str()) {
        let first = plain
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("")
            .to_string();
        if !first.is_empty() {
            return Some(CachedLyrics::Plain(first));
        }
    }

    None
}

fn parse_lrc_lines(raw_lrc: &str) -> Vec<TimedLyricLine> {
    let mut out = Vec::new();
    for line in raw_lrc.lines() {
        let mut rest = line.trim();
        let mut timestamps = Vec::new();

        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close_idx) = after_open.find(']') else {
                break;
            };
            let tag = &after_open[..close_idx];
            if let Some(ms) = parse_lrc_timestamp_ms(tag) {
                timestamps.push(ms);
                rest = &after_open[close_idx + 1..];
            } else {
                break;
            }
        }

        if !timestamps.is_empty() {
            let text = rest.trim().to_string();
            for ms in timestamps {
                out.push(TimedLyricLine {
                    at_ms: Some(ms),
                    text: text.clone(),
                });
            }
        }
    }
    out.sort_by_key(|l| l.at_ms.unwrap_or(0));
    out
}

fn parse_lrc_timestamp_ms(tag: &str) -> Option<u64> {
    let (min_str, sec_part) = tag.split_once(':')?;
    let mins: u64 = min_str.trim().parse().ok()?;
    let (sec_str, frac_ms) = match sec_part.split_once('.') {
        Some((s, f)) => {
            let digits: String = f.chars().take(3).filter(|c| c.is_ascii_digit()).collect();
            let ms: u64 = match digits.len() {
                1 => digits.parse::<u64>().ok()? * 100,
                2 => digits.parse::<u64>().ok()? * 10,
                3 => digits.parse::<u64>().ok()?,
                _ => 0,
            };
            (s, ms)
        }
        None => (sec_part, 0),
    };
    let secs: u64 = sec_str.trim().parse().ok()?;
    Some((mins * 60 + secs) * 1000 + frac_ms)
}
