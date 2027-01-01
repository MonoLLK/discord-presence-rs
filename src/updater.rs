use serde_json::Value;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::thread;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO: &str = "MonoLLK/discord-presence-rs";

#[derive(Clone, Debug)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate(String),
    Available {
        version: String,
        download_url: String,
        html_url: String,
        notes: String,
    },
    Downloading(String),
    Launched(String),
    Error(String),
}

pub struct Updater {
    pub state: UpdateState,
    rx: Option<Receiver<UpdateState>>,
}

impl Updater {
    pub fn new() -> Self {
        Self {
            state: UpdateState::Idle,
            rx: None,
        }
    }

    pub fn poll(&mut self) {
        let Some(rx) = self.rx.as_ref() else {
            return;
        };
        if let Ok(new_state) = rx.try_recv() {
            self.state = new_state;
            self.rx = None;
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.state, UpdateState::Checking | UpdateState::Downloading(_))
    }

    pub fn check_now(&mut self) {
        if self.is_busy() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.state = UpdateState::Checking;
        self.rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(check_github_release());
        });
    }

    pub fn download_and_install(&mut self, version: String, download_url: String) {
        if self.is_busy() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.state = UpdateState::Downloading(version.clone());
        self.rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(download_and_launch(&version, &download_url));
        });
    }
}

fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let trimmed = s.trim().trim_start_matches('v').trim_start_matches('V');
    let core = trimmed.split('-').next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some((major, minor, patch))
}

fn is_newer(remote: &str, current: &str) -> bool {
    match (parse_version(remote), parse_version(current)) {
        (Some(r), Some(c)) => r > c,
        _ => remote.trim_start_matches('v') != current.trim_start_matches('v'),
    }
}

fn check_github_release() -> UpdateState {
    let api_url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let output = Command::new("curl.exe")
        .args([
            "-sS",
            "-L",
            "-m",
            "12",
            "-w",
            "\n%{http_code}",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: NuPresence-Updater",
            &api_url,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let out = match output {
        Ok(o) => o,
        Err(e) => return UpdateState::Error(format!("curl failed: {e}")),
    };

    if !out.status.success() {
        return UpdateState::Error("Cannot reach GitHub (check internet)".to_string());
    }

    let text = String::from_utf8_lossy(&out.stdout);
    let (body, code_str) = match text.rsplit_once('\n') {
        Some((b, c)) => (b, c.trim()),
        None => (text.as_ref(), ""),
    };

    match code_str {
        "404" => {
            return UpdateState::Error(
                "No public GitHub release found yet (or repo is private)".to_string(),
            );
        }
        "403" | "429" => {
            return UpdateState::Error("GitHub rate limit reached — try again later".to_string());
        }
        "200" => {}
        other => {
            return UpdateState::Error(format!("GitHub returned HTTP {other}"));
        }
    }

    let json: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => return UpdateState::Error("Invalid response from GitHub".to_string()),
    };

    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if tag.is_empty() {
        return UpdateState::Error("Latest release has no version tag".to_string());
    }

    if !is_newer(&tag, CURRENT_VERSION) {
        return UpdateState::UpToDate(tag.trim_start_matches('v').to_string());
    }

    let html_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let notes = json
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let mut download_url = String::new();
    if let Some(assets) = json.get("assets").and_then(|v| v.as_array()) {
        for asset in assets {
            let name = asset
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if name.ends_with(".exe") {
                if let Some(url) = asset.get("browser_download_url").and_then(|v| v.as_str()) {
                    download_url = url.to_string();
                    if name.contains("setup") {
                        break;
                    }
                }
            }
        }
    }

    UpdateState::Available {
        version: tag.trim_start_matches('v').to_string(),
        download_url,
        html_url,
        notes,
    }
}

fn download_and_launch(version: &str, url: &str) -> UpdateState {
    if url.is_empty() {
        return UpdateState::Error("Release has no .exe installer attached".to_string());
    }

    let dest: PathBuf = std::env::temp_dir().join(format!("NuPresence-Setup-{version}.exe"));
    let dest_str = dest.to_string_lossy().to_string();

    let status = Command::new("curl.exe")
        .args([
            "-fSL",
            "-m",
            "120",
            "-H",
            "User-Agent: NuPresence-Updater",
            "-o",
            &dest_str,
            url,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status();

    match status {
        Ok(s) if s.success() && dest.exists() => {
            if let Err(e) = Command::new(&dest).spawn() {
                return UpdateState::Error(format!("Failed to launch installer: {e}"));
            }
            UpdateState::Launched(version.to_string())
        }
        _ => UpdateState::Error("Download failed — try again".to_string()),
    }
}
