use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};

#[derive(Debug, Clone)]
pub struct MediaSnapshot {
    pub title: String,
    pub artist: String,
    pub current_secs: u64,
    pub duration_secs: u64,
    pub paused: bool,
}

#[derive(Default)]
struct FallbackClock {
    key: String,
    base_pos: u64,
    seen_at: u64,
}

static FALLBACK_CLOCK: OnceLock<Mutex<FallbackClock>> = OnceLock::new();
static SMTC_MGR: OnceLock<Mutex<Option<GlobalSystemMediaTransportControlsSessionManager>>> =
    OnceLock::new();

fn cached_manager() -> Option<GlobalSystemMediaTransportControlsSessionManager> {
    let cell = SMTC_MGR.get_or_init(|| Mutex::new(None));
    let mut guard = cell.lock().ok()?;
    if let Some(ref mgr) = *guard {
        return Some(mgr.clone());
    }
    let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .ok()?
        .get()
        .ok()?;
    *guard = Some(mgr.clone());
    Some(mgr)
}

fn clear_cached_manager() {
    if let Some(cell) = SMTC_MGR.get() {
        if let Ok(mut g) = cell.lock() {
            *g = None;
        }
    }
}

/// Seconds between Windows FILETIME epoch (1601-01-01) and Unix epoch (1970-01-01).
const WIN_TO_UNIX_SECS: i64 = 11_644_473_600;

const BROWSER_HINTS: &[&str] = &[
    "chrome",
    "msedge",
    "edge",
    "brave",
    "firefox",
    "opera",
    "vivaldi",
    "helium",
    "chromium",
    "arc",
    "zen",
    "floorp",
    "waterfox",
    "thorium",
    "librewolf",
];

const EXCLUDED_SERVICES: &[&str] = &["spotify", "soundcloud", "twitch", "apple music", "netflix"];

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn is_browser_aumid(aumid: &str) -> bool {
    let low = aumid.to_ascii_lowercase();
    BROWSER_HINTS.iter().any(|h| low.contains(h))
}

fn is_excluded_media(title: &str, artist: &str, album: &str) -> bool {
    let combined = format!(
        "{} {} {}",
        title.to_ascii_lowercase(),
        artist.to_ascii_lowercase(),
        album.to_ascii_lowercase()
    );
    EXCLUDED_SERVICES.iter().any(|s| combined.contains(s))
}

/// Computes live playback position from Windows SMTC timeline checkpoint.
/// Chromium/Firefox only update `Position` on play/pause/seek and store the snapshot
/// time in `LastUpdatedTime`, so we must extrapolate elapsed time while playing.
fn compute_live_pos(
    key: &str,
    raw_pos: u64,
    dur: u64,
    last_updated_win_ticks: i64,
    is_playing: bool,
) -> u64 {
    if !is_playing || dur == 0 {
        return raw_pos.min(dur);
    }

    let now = now_unix_secs();
    let updated_unix = (last_updated_win_ticks / 10_000_000) - WIN_TO_UNIX_SECS;

    // Primary: use Windows SMTC's exact LastUpdatedTime when valid (post-2020 and not in future)
    if updated_unix > 1_600_000_000 && (updated_unix as u64) <= now.saturating_add(5) {
        let elapsed = now.saturating_sub(updated_unix as u64);
        return raw_pos.saturating_add(elapsed).min(dur);
    }

    // Fallback: if browser left LastUpdatedTime unset (0), track elapsed locally per (media, raw_pos)
    let cell = FALLBACK_CLOCK.get_or_init(|| Mutex::new(FallbackClock::default()));
    if let Ok(mut guard) = cell.lock() {
        if guard.key != key || guard.base_pos != raw_pos {
            guard.key = key.to_string();
            guard.base_pos = raw_pos;
            guard.seen_at = now;
        }
        let elapsed = now.saturating_sub(guard.seen_at);
        return raw_pos.saturating_add(elapsed).min(dur);
    }

    raw_pos.min(dur)
}

/// Reads the currently active browser media session from Windows SMTC.
/// Works out-of-the-box with Chrome, Edge, Brave, Helium, Firefox, Opera, etc. — no browser extension required!
pub fn read_browser_youtube() -> Option<MediaSnapshot> {
    let mgr = cached_manager()?;
    let sessions = match mgr.GetSessions() {
        Ok(s) => s,
        Err(_) => {
            clear_cached_manager();
            cached_manager()?.GetSessions().ok()?
        }
    };
    let count = sessions.Size().ok()?;

    let mut fallback_paused: Option<MediaSnapshot> = None;

    for i in 0..count {
        let Ok(session) = sessions.GetAt(i) else {
            continue;
        };
        let aumid = session
            .SourceAppUserModelId()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        if !is_browser_aumid(&aumid) {
            continue;
        }

        let Ok(pb) = session.GetPlaybackInfo() else {
            continue;
        };
        let Ok(status) = pb.PlaybackStatus() else {
            continue;
        };
        let is_playing =
            status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        let is_paused = status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused;
        if !is_playing && !is_paused {
            continue;
        }

        let Ok(props_op) = session.TryGetMediaPropertiesAsync() else {
            continue;
        };
        let Ok(props) = props_op.get() else {
            continue;
        };

        let mut title = props
            .Title()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default()
            .trim()
            .to_string();
        if title.is_empty() {
            continue;
        }
        if let Some(stripped) = title.strip_suffix(" - YouTube") {
            title = stripped.trim().to_string();
        }

        let artist = props
            .Artist()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default()
            .trim()
            .to_string();
        let album = props
            .AlbumTitle()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default()
            .trim()
            .to_string();

        if is_excluded_media(&title, &artist, &album) {
            continue;
        }

        let track_key = format!("{aumid}|{title}|{artist}");
        let (current_secs, duration_secs) = match session.GetTimelineProperties() {
            Ok(tl) => {
                let pos_ticks = tl.Position().map(|t| t.Duration).unwrap_or(0).max(0);
                let end_ticks = tl.EndTime().map(|t| t.Duration).unwrap_or(0).max(0);
                let last_upd = tl.LastUpdatedTime().map(|t| t.UniversalTime).unwrap_or(0);
                let raw_pos = (pos_ticks / 10_000_000) as u64;
                let dur = (end_ticks / 10_000_000) as u64;
                let live_pos = compute_live_pos(&track_key, raw_pos, dur, last_upd, is_playing);
                (live_pos, dur)
            }
            Err(_) => (0, 0),
        };

        let snap = MediaSnapshot {
            title,
            artist: if artist.is_empty() {
                "YouTube".to_string()
            } else {
                artist
            },
            current_secs,
            duration_secs,
            paused: is_paused,
        };

        if is_playing {
            return Some(snap);
        }
        if fallback_paused.is_none() {
            fallback_paused = Some(snap);
        }
    }

    fallback_paused
}
