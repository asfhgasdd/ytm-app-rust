# YTM Rust

A lightweight YouTube Music desktop app for Windows written in Rust — no Electron, no WebView, and no GPU usage.

## Download

Download the standalone `ytm-rust.exe` from the [Releases](../../releases/latest) page and run it directly.

## Features

- **Lightweight & Fast** — Native Rust app with minimal RAM/CPU usage and no VRAM usage.
- **YouTube Music Desktop UI** — Familiar desktop layout with Home, Explore, Library, Search with live suggestions, Playlists, and Up Next queue.
- **Offline Downloads & Offline Mode** — Download songs, albums, or playlists with cover art and listen without an internet connection.
- **Google Sign-In** — Sign in to access your Liked Music, playlists, recommendations, and history.
- **Custom Song-Change Popup** — Lightweight floating overlay showing the current track when songs change.
- **Customizable Media Keybinds** — Optional global shortcuts for playback and volume control.
- **Discord Rich Presence** — Optional status integration (off by default).
- **System Tray** — Minimize to tray with quick playback controls.

## Building from Source

Requires Rust (`x86_64-pc-windows-msvc`) and the Windows SDK.

```powershell
cargo build --release
.\target\release\ytm-rust.exe
```
