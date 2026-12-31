# discord-presence-rs

Lightweight, headless **Discord Rich Presence hub written in pure Rust** (~460 KB binary, ~7–8 MB RAM) for Windows.

## Features
- **Antigravity IDE** — Privacy-friendly status (`Typing` / `Thinking` / `Sleeping`) with animated text, custom GIF support, and keyboard-only typing detection (mouse movement ignored, no keylogging).
- **YouTube Live Presence** — Paired with the tiny Chromium extension in `browser-ext/`:
  - Live song/video title, channel name, play/pause state, and native Discord progress bar.
  - Mini live progress bar + timestamp in Discord **Active Now** (`activityType: 2`).
  - Automatic **24 FPS GIF preview** generated in the background from YouTube's **Most Replayed** peak (`yt-dlp` + `ffmpeg`, cached in `yt_gif_cache.json`).
  - One-click **ON/OFF toggle** popup in the browser toolbar (plus `TOGGLE_YOUTUBE.bat`).
- **Path of Exile 2** — Reads the current zone/map live from `Client.txt`.
- **Custom Apps** — Plug & play any game/app through `customApps` in `config.json` with hot-reload.
- **Single-instance guard** & **auto-capped logging** (`64 KB`).

## Setup
1. Copy `config.example.json` to `config.json` and fill in your Discord Application IDs from the [Discord Developer Portal](https://discord.com/developers/applications).
2. Build:
   ```bash
   cargo build --release
   cp target/release/discord-presence.exe .
   ```
3. *(Optional, for YouTube)* Load `browser-ext/` as an unpacked extension in your Chromium browser (`chrome://extensions` or `helium://extensions`).
4. *(Optional, for autostart)* Run `INSTALL_AUTOSTART.bat`.

## Build Windows Installer (`.exe`)
Requires [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`winget install JRSoftware.InnoSetup`):
```powershell
# Public installer (without personal config.json)
ISCC.exe installer\NuPresence.iss

# Local installer (bundles your existing config.json)
ISCC.exe /DWITH_CONFIG=1 installer\NuPresence.iss
```
Output: `dist\NuPresence-Setup.exe` (installs per-user to `%LocalAppData%\Programs\Nu Presence` with Start Menu, optional Desktop shortcut, optional Startup entry, and Add/Remove Programs uninstall support).
