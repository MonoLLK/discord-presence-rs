use serde_json::json;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[link(name = "kernel32")]
extern "system" {
    fn PeekNamedPipe(
        h_named_pipe: *mut c_void,
        lp_buffer: *mut c_void,
        n_buffer_size: u32,
        lp_bytes_read: *mut u32,
        lp_total_bytes_avail: *mut u32,
        lp_bytes_left_this_message: *mut u32,
    ) -> i32;
}

const READ_TIMEOUT: Duration = Duration::from_millis(2000);

pub struct ActivityPayload<'a> {
    pub activity_type: u8,
    pub status_display_type: Option<u8>,
    pub details: &'a str,
    pub state: &'a str,
    pub large_image_key: &'a str,
    pub large_image_text: &'a str,
    pub small_image_key: Option<&'a str>,
    pub small_image_text: Option<&'a str>,
    pub start_ts: u64,
    pub end_ts: Option<u64>,
}

pub struct DiscordIpc {
    pipe: Option<File>,
    client_id: Option<String>,
    pub last_error: Option<String>,
}

impl DiscordIpc {
    pub fn new() -> Self {
        Self {
            pipe: None,
            client_id: None,
            last_error: None,
        }
    }

    pub fn is_connected_to(&self, cid: &str) -> bool {
        self.pipe.is_some() && self.client_id.as_deref() == Some(cid)
    }

    pub fn disconnect(&mut self) {
        self.pipe = None;
        self.client_id = None;
    }

    pub fn connect(&mut self, client_id: &str) -> bool {
        self.disconnect();
        let mut last_err = None;
        for i in 0..10 {
            let path = format!(r"\\.\pipe\discord-ipc-{i}");
            match OpenOptions::new().read(true).write(true).open(&path) {
                Ok(mut pipe) => {
                    let hs = json!({ "v": 1, "client_id": client_id }).to_string();
                    match Self::send_frame(&mut pipe, 0, &hs)
                        .and_then(|_| Self::read_frame(&mut pipe))
                    {
                        Ok(_) => {
                            self.pipe = Some(pipe);
                            self.client_id = Some(client_id.to_string());
                            self.last_error = None;
                            return true;
                        }
                        Err(e) => {
                            last_err = Some(format!("{path} handshake failed: {e}"));
                        }
                    }
                }
                Err(e) => {
                    if i == 0 || e.raw_os_error() != Some(2) {
                        last_err = Some(format!("{path} open failed: {e}"));
                    }
                }
            }
        }
        self.last_error = last_err;
        false
    }

    fn send_frame(pipe: &mut File, opcode: u32, payload: &str) -> io::Result<()> {
        let bytes = payload.as_bytes();
        let mut header = [0u8; 8];
        header[..4].copy_from_slice(&opcode.to_le_bytes());
        header[4..].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        pipe.write_all(&header)?;
        pipe.write_all(bytes)?;
        pipe.flush()
    }

    fn wait_readable(pipe: &File, needed: usize, timeout: Duration) -> io::Result<()> {
        let handle = pipe.as_raw_handle();
        let start = Instant::now();
        loop {
            let mut avail: u32 = 0;
            let ok = unsafe {
                PeekNamedPipe(
                    handle,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut avail,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            if avail as usize >= needed {
                return Ok(());
            }
            if start.elapsed() >= timeout {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "IPC read timeout"));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn read_frame(pipe: &mut File) -> io::Result<String> {
        Self::wait_readable(pipe, 8, READ_TIMEOUT)?;
        let mut header = [0u8; 8];
        pipe.read_exact(&mut header)?;
        let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if len == 0 || len > 1024 * 1024 {
            return Ok(String::new());
        }
        Self::wait_readable(pipe, len, READ_TIMEOUT)?;
        let mut buf = vec![0u8; len];
        pipe.read_exact(&mut buf)?;
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    pub fn set_activity(&mut self, p: ActivityPayload<'_>) -> bool {
        let Some(pipe) = self.pipe.as_mut() else {
            return false;
        };
        let pid = std::process::id();
        let nonce = format!("{}-{}-{}", p.start_ts, pid, now_millis());

        let mut assets = serde_json::Map::new();
        if !p.large_image_key.is_empty() {
            assets.insert("large_image".to_string(), json!(p.large_image_key));
        }
        if !p.large_image_text.is_empty() {
            assets.insert("large_text".to_string(), json!(p.large_image_text));
        }
        if let Some(sk) = p.small_image_key.filter(|s| !s.is_empty()) {
            assets.insert("small_image".to_string(), json!(sk));
        }
        if let Some(st) = p.small_image_text.filter(|s| !s.is_empty()) {
            assets.insert("small_text".to_string(), json!(st));
        }

        let mut timestamps = serde_json::Map::new();
        timestamps.insert("start".to_string(), json!(p.start_ts));
        if let Some(end) = p.end_ts {
            timestamps.insert("end".to_string(), json!(end));
        }

        let mut activity = serde_json::Map::new();
        activity.insert("type".to_string(), json!(p.activity_type));
        if let Some(sdt) = p.status_display_type {
            activity.insert("status_display_type".to_string(), json!(sdt));
        }
        activity.insert("details".to_string(), json!(p.details));
        activity.insert("state".to_string(), json!(p.state));
        activity.insert("timestamps".to_string(), json!(timestamps));
        activity.insert("assets".to_string(), json!(assets));

        let payload = json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": pid,
                "activity": activity
            },
            "nonce": nonce
        })
        .to_string();

        if Self::send_frame(pipe, 1, &payload).is_ok() && Self::read_frame(pipe).is_ok() {
            true
        } else {
            self.disconnect();
            false
        }
    }

    pub fn clear_activity(&mut self) {
        if let Some(pipe) = self.pipe.as_mut() {
            let pid = std::process::id();
            let payload = json!({
                "cmd": "SET_ACTIVITY",
                "args": { "pid": pid, "activity": null },
                "nonce": format!("clear-{}", now_millis())
            })
            .to_string();
            let _ = Self::send_frame(pipe, 1, &payload);
            let _ = Self::read_frame(pipe);
        }
    }
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}
