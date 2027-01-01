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

/// Reads the currently active browser media session from Windows SMTC.
/// Works out-of-the-box with Chrome, Edge, Brave, Helium, Firefox, Opera, etc. — no browser extension required!
pub fn read_browser_youtube() -> Option<MediaSnapshot> {
    let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .ok()?
        .get()
        .ok()?;
    let sessions = mgr.GetSessions().ok()?;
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
        // Clean common browser suffixes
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

        let (current_secs, duration_secs) = match session.GetTimelineProperties() {
            Ok(tl) => {
                let pos_ticks = tl.Position().map(|t| t.Duration).unwrap_or(0).max(0);
                let end_ticks = tl.EndTime().map(|t| t.Duration).unwrap_or(0).max(0);
                let pos = (pos_ticks / 10_000_000) as u64;
                let dur = (end_ticks / 10_000_000) as u64;
                (pos.min(dur), dur)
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
