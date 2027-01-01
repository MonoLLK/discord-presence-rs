# Nu Presence (`discord-presence-rs`)

[![Download Latest Installer](https://img.shields.io/badge/Download-NuPresence--Setup.exe-3DAEE9?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/MonoLLK/discord-presence-rs/releases/latest)

Lightweight **Discord Rich Presence hub written in pure Rust** (~4 MB installer) for Windows — install and run with built-in plug-and-play defaults.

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
**Nu Presence** ships with built-in Discord Application IDs and animated GIF defaults — just install and run (a fresh `config.json` is created automatically on first launch).

### Build Windows Installer (`.exe`)
Requires [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`winget install JRSoftware.InnoSetup`):
```powershell
cargo build --release
Copy-Item target\release\discord-presence.exe discord-presence.exe -Force
ISCC.exe installer\NuPresence.iss
```
Output: `dist\NuPresence-Setup.exe` (installs per-user to `%LocalAppData%\Programs\Nu Presence` with Start Menu, optional Desktop shortcut, optional Startup entry, and Add/Remove Programs uninstall support).

### Optional
- *(Optional browser extension)* YouTube & Shorts work **automatically out-of-the-box** via Windows Media Controls (no extension needed!). If you want instant exact `videoId` detection before search, you can optionally load `browser-ext/` in `chrome://extensions` or `helium://extensions`.
- *(Manual customization)* Edit `config.json` (or use the built-in **Settings** UI) if you want custom paths or your own Discord Application IDs.
