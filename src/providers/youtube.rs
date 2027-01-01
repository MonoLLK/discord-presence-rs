use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::providers::{Context, DetectedActivity};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_CACHE_ENTRIES: usize = 300;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct YtState {
    #[serde(default)]
    active: bool,
    #[serde(default)]
    video_id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    channel: String,
    #[serde(default)]
    current_time: u64,
    #[serde(default)]
    duration: u64,
    #[serde(default)]
    paused: bool,
    #[serde(skip)]
    updated_at: u64,
}

#[derive(Default)]
struct GifCache {
    urls: HashMap<String, String>,
    failed: HashSet<String>,
    pending_job: Option<(String, u64)>,
    worker_busy: bool,
    loaded: bool,
}

#[derive(Default)]
struct SearchCache {
    ids: HashMap<String, Option<String>>,
    in_flight: HashSet<String>,
}

static YT_STATE: OnceLock<Mutex<YtState>> = OnceLock::new();
static GIF_CACHE: OnceLock<Mutex<GifCache>> = OnceLock::new();
static SEARCH_CACHE: OnceLock<Mutex<SearchCache>> = OnceLock::new();
static GIF_TOOLS_OK: OnceLock<bool> = OnceLock::new();

fn has_gif_tools() -> bool {
    *GIF_TOOLS_OK.get_or_init(|| {
        let ok_yt = Command::new("yt-dlp")
            .creation_flags(CREATE_NO_WINDOW)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success());
        if !ok_yt {
            return false;
        }
        Command::new("ffmpeg")
            .creation_flags(CREATE_NO_WINDOW)
            .arg("-version")
            .output()
            .is_ok_and(|o| o.status.success())
    })
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn state_cell() -> &'static Mutex<YtState> {
    YT_STATE.get_or_init(|| Mutex::new(YtState::default()))
}

fn cache_cell() -> &'static Mutex<GifCache> {
    GIF_CACHE.get_or_init(|| Mutex::new(GifCache::default()))
}

fn search_cell() -> &'static Mutex<SearchCache> {
    SEARCH_CACHE.get_or_init(|| Mutex::new(SearchCache::default()))
}

fn url_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn extract_first_video_id(html: &str) -> Option<String> {
    const NEEDLE: &str = "\"videoId\":\"";
    let mut rest = html;
    while let Some(idx) = rest.find(NEEDLE) {
        let after = &rest[idx + NEEDLE.len()..];
        if after.len() >= 11 {
            let cand = &after[..11];
            if cand
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                && after.as_bytes().get(11) == Some(&b'"')
            {
                return Some(cand.to_string());
            }
        }
        rest = after;
    }
    None
}

fn lookup_video_id_http(title: &str, channel: &str) -> Option<String> {
    let query = if channel.is_empty() || channel.eq_ignore_ascii_case("YouTube") {
        title.to_string()
    } else {
        format!("{title} {channel}")
    };
    let url = format!(
        "https://www.youtube.com/results?search_query={}",
        url_encode_query(&query)
    );
    let out = Command::new("curl.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-sSL",
            "-m",
            "8",
            "-H",
            "User-Agent: Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
            "-H",
            "Accept-Language: en-US,en;q=0.9",
            &url,
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let html = String::from_utf8_lossy(&out.stdout);
    extract_first_video_id(&html)
}

fn resolve_video_id_async(title: &str, channel: &str) -> Option<String> {
    let key = format!("{title}|{channel}");
    let mut guard = search_cell().lock().ok()?;
    if let Some(cached) = guard.ids.get(&key) {
        return cached.clone();
    }
    if guard.in_flight.contains(&key) {
        return None;
    }
    // Bound in-memory search cache
    if guard.ids.len() > MAX_CACHE_ENTRIES {
        guard.ids.clear();
    }
    guard.in_flight.insert(key.clone());
    drop(guard);

    let t = title.to_string();
    let c = channel.to_string();
    thread::spawn(move || {
        let found = lookup_video_id_http(&t, &c);
        if let Ok(mut g) = search_cell().lock() {
            g.in_flight.remove(&key);
            g.ids.insert(key, found);
        }
    });
    None
}

fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn cache_file() -> PathBuf {
    app_dir().join("yt_gif_cache.json")
}

fn cleanup_stale_tmp() {
    let tmp_dir = app_dir().join("assets").join("yt_tmp");
    if let Ok(entries) = fs::read_dir(&tmp_dir) {
        for e in entries.flatten() {
            let _ = fs::remove_file(e.path());
        }
    }
}

fn load_cache_once(cache: &mut GifCache) {
    if cache.loaded {
        return;
    }
    cache.loaded = true;
    if let Ok(raw) = fs::read_to_string(cache_file()) {
        if let Ok(map) = serde_json::from_str::<HashMap<String, String>>(&raw) {
            cache.urls = map;
        }
    }
}

fn save_cache(urls: &mut HashMap<String, String>) {
    // Keep cache bounded so disk & RAM never grow endlessly
    if urls.len() > MAX_CACHE_ENTRIES {
        let excess = urls.len() - MAX_CACHE_ENTRIES;
        let keys: Vec<String> = urls.keys().take(excess).cloned().collect();
        for k in keys {
            urls.remove(&k);
        }
    }
    if let Ok(json) = serde_json::to_string_pretty(urls) {
        let _ = fs::write(cache_file(), json);
    }
}

fn find_peak_start_sec(url: &str, duration: u64) -> u64 {
    if let Ok(out) = Command::new("yt-dlp")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "--no-playlist",
            "--no-warnings",
            "--skip-download",
            "--print",
            "%(heatmap)j",
            url,
        ])
        .output()
    {
        if out.status.success() {
            let raw = String::from_utf8_lossy(&out.stdout);
            if let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(raw.trim()) {
                let mut best_val = -1.0f64;
                let mut best_start = 0.0f64;
                for seg in arr {
                    let v = seg.get("value").and_then(|x| x.as_f64()).unwrap_or(0.0);
                    let st = seg.get("start_time").and_then(|x| x.as_f64()).unwrap_or(0.0);
                    let en = seg.get("end_time").and_then(|x| x.as_f64()).unwrap_or(st);
                    if st >= 5.0 && (duration == 0 || en < (duration as f64 - 4.0)) && v > best_val {
                        best_val = v;
                        best_start = st;
                    }
                }
                if best_val > 0.0 {
                    return best_start.round() as u64;
                }
            }
        }
    }

    if duration > 40 {
        (duration / 3).min(60)
    } else if duration > 10 {
        3
    } else {
        0
    }
}

fn build_and_upload_gif(video_id: &str, duration: u64) -> Option<String> {
    let tmp_dir = app_dir().join("assets").join("yt_tmp");
    let _ = fs::create_dir_all(&tmp_dir);

    let clip_path = tmp_dir.join(format!("{video_id}.mp4"));
    let gif_path = tmp_dir.join(format!("{video_id}.gif"));
    let _ = fs::remove_file(&clip_path);
    let _ = fs::remove_file(&gif_path);

    let url = format!("https://www.youtube.com/watch?v={video_id}");
    let start_sec = find_peak_start_sec(&url, duration);
    let end_sec = start_sec + 4;
    let section = format!("*{start_sec}-{end_sec}");

    let dl_ok = Command::new("yt-dlp")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "--no-playlist",
            "--no-warnings",
            "-q",
            "-f",
            "bv[height<=360][ext=mp4]/bv[height<=360]/worst[ext=mp4]/worst",
            "--download-sections",
            &section,
            "-o",
            clip_path.to_str()?,
            &url,
        ])
        .status()
        .ok()
        .is_some_and(|s| s.success());

    if !dl_ok || !clip_path.exists() {
        let _ = fs::remove_file(&clip_path);
        return None;
    }

    let ff_ok = Command::new("ffmpeg")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-y",
            "-loglevel",
            "error",
            "-i",
            clip_path.to_str()?,
            "-t",
            "3.0",
            "-vf",
            "fps=24,scale=280:-1:flags=lanczos,split[s0][s1];[s0]palettegen=max_colors=128:stats_mode=diff[p];[s1][p]paletteuse=dither=bayer:bayer_scale=4",
            "-loop",
            "0",
            gif_path.to_str()?,
        ])
        .status()
        .ok()
        .is_some_and(|s| s.success());

    let _ = fs::remove_file(&clip_path);
    if !ff_ok || !gif_path.exists() {
        let _ = fs::remove_file(&gif_path);
        return None;
    }

    let upload_arg = format!("files[]=@{}", gif_path.to_str()?);
    let out = Command::new("curl.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-sS", "--max-time", "30", "-F", &upload_arg, "https://pomf2.lain.la/upload.php"])
        .output()
        .ok()?;
    let _ = fs::remove_file(&gif_path);

    let resp: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    if resp.get("success").and_then(|v| v.as_bool()) == Some(true) {
        let gif_url = resp
            .get("files")?
            .get(0)?
            .get("url")?
            .as_str()?
            .to_string();
        if gif_url.starts_with("https://") {
            return Some(gif_url);
        }
    }
    None
}

/// Single-concurrency GIF worker: prevents spawning multiple yt-dlp/ffmpeg processes
/// if the user skips rapidly through songs (always prioritizes the latest video!).
fn ensure_gif_async(video_id: &str, duration: u64) -> Option<String> {
    let mut cache = cache_cell().lock().ok()?;
    load_cache_once(&mut cache);

    if let Some(url) = cache.urls.get(video_id) {
        return Some(url.clone());
    }
    if cache.failed.contains(video_id) || !has_gif_tools() {
        return None;
    }

    // Queue/replace pending job with latest watched video
    cache.pending_job = Some((video_id.to_string(), duration));
    if cache.worker_busy {
        return None;
    }

    cache.worker_busy = true;
    thread::spawn(|| loop {
        let job = {
            let Ok(mut c) = cache_cell().lock() else { break };
            let next = c.pending_job.take();
            if next.is_none() {
                c.worker_busy = false;
            }
            next
        };
        let Some((vid, dur)) = job else { break };

        // Skip if already cached while queued
        let already = cache_cell()
            .lock()
            .ok()
            .is_some_and(|c| c.urls.contains_key(&vid) || c.failed.contains(&vid));
        if already {
            continue;
        }

        let result = build_and_upload_gif(&vid, dur);
        if let Ok(mut c) = cache_cell().lock() {
            match result {
                Some(url) => {
                    c.urls.insert(vid, url);
                    save_cache(&mut c.urls);
                }
                None => {
                    c.failed.insert(vid);
                }
            }
        }
    });
    None
}

fn read_http_request(s: &mut TcpStream) -> Option<(String, String)> {
    let _ = s.set_nodelay(true);
    let _ = s.set_read_timeout(Some(Duration::from_millis(400)));
    let _ = s.set_write_timeout(Some(Duration::from_millis(400)));

    let mut raw: Vec<u8> = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let mut header_end: Option<usize> = None;
    let mut content_len: usize = 0;

    loop {
        let n = s.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&chunk[..n]);
        if raw.len() > 16 * 1024 {
            return None;
        }

        if header_end.is_none() {
            if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = Some(pos + 4);
                let headers = String::from_utf8_lossy(&raw[..pos]);
                for line in headers.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
            }
        }

        if let Some(he) = header_end {
            if raw.len() >= he + content_len {
                let headers = String::from_utf8_lossy(&raw[..he]).into_owned();
                let body = String::from_utf8_lossy(&raw[he..he + content_len]).into_owned();
                return Some((headers, body));
            }
        }
    }
    None
}

pub fn start_listener() {
    cleanup_stale_tmp();
    thread::spawn(|| {
        let Ok(listener) = TcpListener::bind("127.0.0.1:17420") else {
            return;
        };
        for stream in listener.incoming().flatten() {
            let mut s = stream;
            let Some((headers, body)) = read_http_request(&mut s) else {
                let _ = s.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
                continue;
            };

            if headers.starts_with("OPTIONS ") {
                let resp = "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
                let _ = s.write_all(resp.as_bytes());
                continue;
            }

            if headers.starts_with("POST /youtube") {
                if let Ok(mut parsed) = serde_json::from_str::<YtState>(body.trim()) {
                    parsed.updated_at = now_secs();
                    if let Ok(mut guard) = state_cell().lock() {
                        *guard = parsed;
                    }
                }
            }

            let resp = "HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: *\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}";
            let _ = s.write_all(resp.as_bytes());
        }
    });
}

fn fmt_time(secs: u64) -> String {
    let m = secs / 60;
    let s = secs % 60;
    format!("{m}:{s:02}")
}

fn mini_bar(cur: u64, dur: u64, style: &str) -> String {
    const SLOTS: usize = 8;
    if dur == 0 {
        return String::new();
    }
    let ratio = (cur.min(dur) as f64) / (dur as f64);
    if style == "dot" {
        let pos = ((ratio * (SLOTS - 1) as f64).round() as usize).min(SLOTS - 1);
        let mut bar = String::with_capacity(SLOTS * 3);
        for i in 0..SLOTS {
            if i == pos {
                bar.push('◉');
            } else {
                bar.push('─');
            }
        }
        return bar;
    }

    let (fill_ch, empty_ch) = match style {
        "gem" => ('◆', '◇'),
        "heart" => ('♥', '♡'),
        _ => ('▰', '▱'),
    };
    let filled = ((ratio * SLOTS as f64).round() as usize).min(SLOTS);
    let mut bar = String::with_capacity(SLOTS * 3);
    for i in 0..SLOTS {
        if i < filled {
            bar.push(fill_ch);
        } else {
            bar.push(empty_ch);
        }
    }
    bar
}

fn truncate(s: &str, max_chars: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= max_chars {
        return t.to_string();
    }
    let mut out: String = t.chars().take(max_chars.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

pub fn detect(ctx: &Context<'_>) -> Option<DetectedActivity> {
    let app_cfg = ctx.cfg.apps.get("youtube")?;
    if !app_cfg.enabled {
        return None;
    }

    let guard = state_cell().lock().ok()?;
    let ext_st = guard.clone();
    drop(guard);

    let now = now_secs();
    // 1. Prefer browser extension if active & fresh (gives exact videoId immediately)
    let use_ext = ext_st.active
        && !ext_st.video_id.is_empty()
        && now.saturating_sub(ext_st.updated_at) <= 180;

    let (video_id, title, channel, live_cur, duration, paused) = if use_ext {
        // Smoothly extrapolate playback position even while the browser tab is throttled in background
        let cur = if !ext_st.paused && ext_st.duration > 0 {
            ext_st
                .current_time
                .saturating_add(now.saturating_sub(ext_st.updated_at))
                .min(ext_st.duration)
        } else {
            ext_st.current_time
        };
        (
            ext_st.video_id,
            ext_st.title,
            ext_st.channel,
            cur,
            ext_st.duration,
            ext_st.paused,
        )
    } else {
        // 2. Zero-setup fallback: read active browser media directly from Windows SMTC!
        let snap = crate::smtc::read_browser_youtube()?;
        let vid = resolve_video_id_async(&snap.title, &snap.artist).unwrap_or_default();
        (
            vid,
            snap.title,
            snap.artist,
            snap.current_secs,
            snap.duration_secs,
            snap.paused,
        )
    };

    let image_url = if !video_id.is_empty() {
        if ctx.cfg.youtube_cover_mode == "static" {
            format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", video_id)
        } else {
            ensure_gif_async(&video_id, duration)
                .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", video_id))
        }
    } else {
        app_cfg.large_image_key.clone()
    };

    let details = if paused {
        truncate(&format!("⏸ {}", title), 120)
    } else {
        truncate(&title, 120)
    };
    let style = ctx.cfg.youtube_bar_style.as_str();
    let state = if duration > 0 {
        let dur_str = fmt_time(duration);
        let pause_prefix = if paused { "⏸ " } else { "" };
        match style {
            "clean" => {
                if paused {
                    truncate(&format!("{} · Paused ({})", channel, dur_str), 120)
                } else {
                    truncate(&format!("{} · {}", channel, dur_str), 120)
                }
            }
            "live" => {
                let bar = mini_bar(live_cur, duration, "bar");
                let cur_str = fmt_time(live_cur);
                truncate(
                    &format!("{}{} {} {} · {}", pause_prefix, cur_str, bar, dur_str, channel),
                    120,
                )
            }
            // "bar" (▰▱), "dot" (─◉─), "gem" (◆◇), "heart" (♥♡) — rate-limit safe!
            other => {
                let bar = mini_bar(live_cur, duration, other);
                truncate(
                    &format!("{}{} {} · {}", pause_prefix, bar, dur_str, channel),
                    120,
                )
            }
        }
    } else if paused {
        truncate(&format!("{} · Paused", channel), 120)
    } else {
        truncate(&channel, 120)
    };

    let (start_ts, end_ts) = if !paused && duration > 0 {
        let s_ts = now.saturating_sub(live_cur);
        let e_ts = s_ts + duration;
        (Some(s_ts), Some(e_ts))
    } else {
        (Some(now), None)
    };

    Some(DetectedActivity {
        id: "youtube".to_string(),
        client_id: ctx.resolve_client_id(&app_cfg.client_id),
        activity_type: app_cfg.activity_type,
        status_display_type: Some(2), // Show actual video title in Active Now & Member List!
        details,
        state,
        large_image_key: image_url,
        large_image_text: truncate(&title, 100),
        small_image_key: None,
        small_image_text: None,
        start_ts,
        end_ts,
    })
}
