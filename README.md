# YTM Rust — Zero-VRAM YouTube Music Desktop Player

A lightweight, **100% pure-Rust** YouTube Music desktop application for Windows engineered for **0 MB VRAM** (zero GPU APIs, zero Electron/WebView2, zero Python/yt-dlp), ultra-low RAM (~100 MB during playback), and faithful desktop `music.youtube.com` UI/UX parity.

## Download

Grab the standalone Windows executable (`ytm-rust.exe`, ~11 MB, no installer or runtime required) from the [Releases](../../releases/latest) page.

## Highlights

- **100% Pure Rust**: Native YouTube Music Innertube API client, pure-Rust audio demuxing/decoding (`symphonia` + `symphonia-opus`), WASAPI audio output (`cpal`), HTTP Range streaming (`reqwest` + `rustls`), and a multi-threaded CPU software rasterizer.
- **0.00 MB VRAM (Zero GPU Usage)**: Custom persistent multi-threaded horizontal-band CPU rasterizer for `egui` presenting directly to Win32 GDI via `softbuffer`. Zero Direct3D, Vulkan, OpenGL, DXGI, or WebView2 initialization.
- **Smooth & Ultra-Low Resource Footprint**:
  - ~105 MB RAM during active playback, ~0% CPU when idle/paused, and display-FPS frame pacing (60 / 120 / 144 / 165 / 240 Hz).
  - Asynchronous lookahead HTTP Range prefetching into a 4 MB bounded LRU cache + 2.5 s PCM audio ring buffer to prevent mid-song cutouts.
  - Bounded-RAM LRU artwork caches (hero covers, blurred backdrops, row thumbnails) and virtualized playlist scrolling for large playlists.
- **Faithful Desktop `music.youtube.com` UI**:
  - Full-bleed blurred album/playlist cover backdrops, high-res artwork, symmetrically centered bottom player bar, live instant search suggestions, full playlist menus (Edit General/Collaborate, Privacy & Voting dropdowns, Share dialog, upward `⋮` menu), and full multilingual/Unicode script support (Latin, Cyrillic, CJK, Arabic, Hebrew, Thai, Greek, etc.).
- **Offline Downloads & Offline Mode**:
  - Download any song, album, or playlist with cover art directly to disk (M4A/AAC or WebM/Opus).
  - Local-first playback automatically plays already-downloaded songs straight from disk.
  - Dedicated **Offline Mode** disables all network traffic and lets you search, play, shuffle, and manage downloaded songs (plus any `.m4a`, `.webm`, `.mp3`, `.flac`, `.ogg`, `.wav` files in the downloads folder).
- **Custom Non-Native Song-Change Popup Notification**:
  - Floating CPU-rendered layered card (`tiny-skia` + `ab_glyph` -> Win32 `UpdateLayeredWindow`) with rounded corners, soft shadow, cover art, countdown bar, hover-to-pause-dismiss, and optional media controls.
  - Does **not** use native Windows toast notifications, never steals focus, and uses 0 MB VRAM.
- **Normal Google Sign-In & Encrypted Credentials**:
  - Sign in normally through Google Sign-In (plus optional manual cookie/cURL/header import) with automatic rotated cookie persistence.
  - Unlocks personalized Home, Liked Music, Playlists (with full pagination), Listening History, playlist editing, and Like/Unlike syncing.
  - Session credentials are encrypted on disk with Windows **DPAPI** (`CryptProtectData`).
- **Optional Customizable Global Media Keybinds**:
  - System-wide Win32 hotkeys (`RegisterHotKey`), disabled by default and individually configurable in **Settings -> Keybinds** with live key-combo recording.
- **Optional Discord Rich Presence**:
  - Native pure-Rust Windows named-pipe Discord IPC (`\\.\pipe\discord-ipc-0..9`) showing song title, artist, album art, elapsed/remaining timestamps, and optional *"Listen on YouTube Music"* button (**off by default**).
- **System Tray Integration**:
  - Zero-white-flash restore from tray with quick Play/Pause, Next, Previous, Show/Hide, and Quit controls.

## Building from Source

Requires Rust (`x86_64-pc-windows-msvc` toolchain) and Windows SDK (for embedding the application icon via `build.rs`).

```powershell
# Run unit tests
cargo test -- --skip live_

# Build optimized release executable
cargo build --release

# Launch
.\target\release\ytm-rust.exe
```

## Architecture

| Module | Purpose |
| --- | --- |
| `src/ytmusic/` | Pure-Rust YouTube Music Innertube API client, continuation/search parsers, Google Sign-In flow, and `SAPISIDHASH` + cookie rotation auth |
| `src/audio/` | Dedicated `cpal` WASAPI + `symphonia 0.6` + `symphonia-opus` engine with async lookahead HTTP Range prefetching & loudness normalization |
| `src/render/software.rs` | Zero-VRAM multi-threaded CPU software rasterizer for `egui` into `softbuffer` |
| `src/popup/` | Custom non-native Win32 layered song-change popup card (`tiny-skia` + `ab_glyph` + `UpdateLayeredWindow`) |
| `src/offline/` | Offline download manager, cover art caching, local catalog, and local audio discovery |
| `src/hotkeys/` | Optional customizable global media hotkeys (`RegisterHotKey`) |
| `src/discord_rpc.rs` | Pure-Rust Discord Rich Presence IPC client (disabled by default) |
| `src/tray/` | Lightweight Win32 `Shell_NotifyIconW` system tray icon and menu |
| `src/images.rs` | Bounded-RAM LRU thumbnail, hi-res hero, and blurred cover backdrop caches |
| `src/fonts.rs` | Automatic system multilingual/CJK/Unicode fallback font loader |
| `src/config.rs` | Atomic persistent JSON settings, DPAPI credential encryption, and Win32 RAM metrics |
| `src/ui/` | Desktop YouTube Music UI (Home, Explore, Library, Search, Downloads, Playlists, Up Next, Settings) |
