use crate::model::{AccountInfo, AudioQuality, RepeatMode, Track, VideoQuality};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

/// Actions that can be bound to optional customizable global media keybinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum KeybindAction {
    PlayPause,
    NextTrack,
    PrevTrack,
    VolumeUp,
    VolumeDown,
    MuteToggle,
    SeekForward,
    SeekBackward,
    LikeToggle,
    ShowHideWindow,
    ShowPopup,
}

impl KeybindAction {
    pub const ALL: &'static [KeybindAction] = &[
        KeybindAction::PlayPause,
        KeybindAction::NextTrack,
        KeybindAction::PrevTrack,
        KeybindAction::VolumeUp,
        KeybindAction::VolumeDown,
        KeybindAction::MuteToggle,
        KeybindAction::SeekForward,
        KeybindAction::SeekBackward,
        KeybindAction::LikeToggle,
        KeybindAction::ShowHideWindow,
        KeybindAction::ShowPopup,
    ];

    pub fn label(self) -> &'static str {
        match self {
            KeybindAction::PlayPause => "Play / Pause",
            KeybindAction::NextTrack => "Next Track",
            KeybindAction::PrevTrack => "Previous Track",
            KeybindAction::VolumeUp => "Volume Up (+5%)",
            KeybindAction::VolumeDown => "Volume Down (-5%)",
            KeybindAction::MuteToggle => "Mute / Unmute",
            KeybindAction::SeekForward => "Seek Forward (+10s)",
            KeybindAction::SeekBackward => "Seek Backward (-10s)",
            KeybindAction::LikeToggle => "Like / Unlike Track",
            KeybindAction::ShowHideWindow => "Show / Hide Window",
            KeybindAction::ShowPopup => "Show Now-Playing Popup",
        }
    }

    pub fn hotkey_id(self) -> i32 {
        match self {
            KeybindAction::PlayPause => 1001,
            KeybindAction::NextTrack => 1002,
            KeybindAction::PrevTrack => 1003,
            KeybindAction::VolumeUp => 1004,
            KeybindAction::VolumeDown => 1005,
            KeybindAction::MuteToggle => 1006,
            KeybindAction::SeekForward => 1007,
            KeybindAction::SeekBackward => 1008,
            KeybindAction::LikeToggle => 1009,
            KeybindAction::ShowHideWindow => 1010,
            KeybindAction::ShowPopup => 1011,
        }
    }
}

/// Customizable keyboard shortcut (modifiers + Win32 virtual key code).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyCombo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Windows Virtual-Key code (VK_*).
    pub vk: u32,
    /// Human-readable key label (e.g. "MediaPlayPause", "Right", "Space", "F9", "P").
    pub key_name: String,
}

impl KeyCombo {
    pub fn display(&self) -> String {
        let mut parts = Vec::with_capacity(5);
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        if self.win {
            parts.push("Win".to_string());
        }
        parts.push(self.key_name.clone());
        parts.join(" + ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeybindEntry {
    pub enabled: bool,
    pub combo: Option<KeyCombo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PopupPosition {
    #[default]
    BottomRight,
    BottomLeft,
    TopRight,
    TopLeft,
}

impl PopupPosition {
    pub const ALL: &'static [PopupPosition] = &[
        PopupPosition::BottomRight,
        PopupPosition::BottomLeft,
        PopupPosition::TopRight,
        PopupPosition::TopLeft,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PopupPosition::BottomRight => "Bottom Right",
            PopupPosition::BottomLeft => "Bottom Left",
            PopupPosition::TopRight => "Top Right",
            PopupPosition::TopLeft => "Top Left",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PopupSettings {
    pub enabled: bool,
    pub position: PopupPosition,
    pub duration_secs: f32,
    pub opacity: f32,
    pub only_when_unfocused: bool,
    pub show_controls: bool,
}

impl Default for PopupSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            position: PopupPosition::BottomRight,
            duration_secs: 4.5,
            opacity: 0.96,
            only_when_unfocused: false,
            show_controls: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AccentTheme {
    #[default]
    YouTubeRed,
    OceanBlue,
    Emerald,
    Violet,
    Amber,
}

impl AccentTheme {
    pub const ALL: &'static [AccentTheme] = &[
        AccentTheme::YouTubeRed,
        AccentTheme::OceanBlue,
        AccentTheme::Emerald,
        AccentTheme::Violet,
        AccentTheme::Amber,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AccentTheme::YouTubeRed => "YouTube Red",
            AccentTheme::OceanBlue => "Ocean Blue",
            AccentTheme::Emerald => "Emerald",
            AccentTheme::Violet => "Violet",
            AccentTheme::Amber => "Amber",
        }
    }

    pub fn rgb(self) -> [u8; 3] {
        match self {
            AccentTheme::YouTubeRed => [255, 0, 51],
            AccentTheme::OceanBlue => [45, 140, 255],
            AccentTheme::Emerald => [29, 209, 130],
            AccentTheme::Violet => [168, 85, 247],
            AccentTheme::Amber => [245, 158, 11],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    // Playback
    pub volume: f32,
    pub muted: bool,
    pub repeat_mode: RepeatMode,
    pub shuffle: bool,
    pub audio_quality: AudioQuality,
    pub video_quality: VideoQuality,
    pub normalize_loudness: bool,
    pub auto_radio: bool,
    pub prefer_m4a_downloads: bool,

    // Offline & storage
    pub offline_mode: bool,
    pub download_dir: PathBuf,
    pub max_thumbnail_cache_mb: usize,

    // Custom song-change popup (non-native!)
    pub popup: PopupSettings,

    // Optional customizable global keybinds
    pub global_keybinds_enabled: bool,
    pub keybinds: BTreeMap<KeybindAction, KeybindEntry>,

    // Appearance & window
    pub accent: AccentTheme,
    pub compact_mode: bool,
    pub minimize_to_tray: bool,
    pub window_width: u32,
    pub window_height: u32,
    pub window_maximized: bool,

    // Discord Rich Presence (off by default!)
    pub discord_rpc_enabled: bool,
    pub discord_rpc_client_id: String,
    pub discord_rpc_show_buttons: bool,

    // Account metadata (credentials stored encrypted separately via DPAPI)
    pub account_info: Option<AccountInfo>,
    pub auth_user_index: u8,

    // Session persistence
    pub last_track: Option<Track>,
    pub recent_searches: Vec<String>,
    pub pinned_playlists: Vec<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        let download_dir = default_download_dir();
        Self {
            volume: 0.80,
            muted: false,
            repeat_mode: RepeatMode::Off,
            shuffle: false,
            audio_quality: AudioQuality::High,
            video_quality: VideoQuality::Auto,
            normalize_loudness: true,
            auto_radio: true,
            prefer_m4a_downloads: true,
            offline_mode: false,
            download_dir,
            max_thumbnail_cache_mb: 24,
            popup: PopupSettings::default(),
            global_keybinds_enabled: false, // Optional! User can enable & customize any time
            keybinds: default_keybinds(),
            accent: AccentTheme::YouTubeRed,
            compact_mode: false,
            minimize_to_tray: true,
            window_width: 1200,
            window_height: 780,
            window_maximized: false,
            discord_rpc_enabled: false,
            discord_rpc_client_id: String::new(),
            discord_rpc_show_buttons: true,
            account_info: None,
            auth_user_index: 0,
            last_track: None,
            recent_searches: Vec::new(),
            pinned_playlists: Vec::new(),
        }
    }
}

pub fn default_keybinds() -> BTreeMap<KeybindAction, KeybindEntry> {
    let mut map = BTreeMap::new();
    // Standard optional media & shortcut defaults (Win32 VK codes)
    map.insert(
        KeybindAction::PlayPause,
        KeybindEntry {
            enabled: true,
            combo: Some(KeyCombo {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
                vk: 0x20, // VK_SPACE
                key_name: "Space".into(),
            }),
        },
    );
    map.insert(
        KeybindAction::NextTrack,
        KeybindEntry {
            enabled: true,
            combo: Some(KeyCombo {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
                vk: 0x27, // VK_RIGHT
                key_name: "Right".into(),
            }),
        },
    );
    map.insert(
        KeybindAction::PrevTrack,
        KeybindEntry {
            enabled: true,
            combo: Some(KeyCombo {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
                vk: 0x25, // VK_LEFT
                key_name: "Left".into(),
            }),
        },
    );
    map.insert(
        KeybindAction::VolumeUp,
        KeybindEntry {
            enabled: true,
            combo: Some(KeyCombo {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
                vk: 0x26, // VK_UP
                key_name: "Up".into(),
            }),
        },
    );
    map.insert(
        KeybindAction::VolumeDown,
        KeybindEntry {
            enabled: true,
            combo: Some(KeyCombo {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
                vk: 0x28, // VK_DOWN
                key_name: "Down".into(),
            }),
        },
    );
    map.insert(
        KeybindAction::MuteToggle,
        KeybindEntry {
            enabled: true,
            combo: Some(KeyCombo {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
                vk: 0x4D, // 'M'
                key_name: "M".into(),
            }),
        },
    );
    map.insert(
        KeybindAction::SeekForward,
        KeybindEntry {
            enabled: false,
            combo: Some(KeyCombo {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
                vk: 0x4C, // 'L'
                key_name: "L".into(),
            }),
        },
    );
    map.insert(
        KeybindAction::SeekBackward,
        KeybindEntry {
            enabled: false,
            combo: Some(KeyCombo {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
                vk: 0x4A, // 'J'
                key_name: "J".into(),
            }),
        },
    );
    map.insert(
        KeybindAction::LikeToggle,
        KeybindEntry {
            enabled: false,
            combo: Some(KeyCombo {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
                vk: 0x4B, // 'K'
                key_name: "K".into(),
            }),
        },
    );
    map.insert(
        KeybindAction::ShowHideWindow,
        KeybindEntry {
            enabled: false,
            combo: Some(KeyCombo {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
                vk: 0x59, // 'Y'
                key_name: "Y".into(),
            }),
        },
    );
    map.insert(
        KeybindAction::ShowPopup,
        KeybindEntry {
            enabled: false,
            combo: Some(KeyCombo {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
                vk: 0x4E, // 'N'
                key_name: "N".into(),
            }),
        },
    );
    map
}

pub fn app_data_dir() -> PathBuf {
    if let Some(proj) = ProjectDirs::from("com", "ytmrust", "ytm-rust") {
        let dir = proj.config_dir().to_path_buf();
        let _ = fs::create_dir_all(&dir);
        dir
    } else {
        let dir = PathBuf::from("ytm-rust-data");
        let _ = fs::create_dir_all(&dir);
        dir
    }
}

pub fn default_download_dir() -> PathBuf {
    if let Some(user_dirs) = directories::UserDirs::new() {
        if let Some(audio) = user_dirs.audio_dir() {
            return audio.join("YTM-Rust");
        }
        return user_dirs.home_dir().join("Music").join("YTM-Rust");
    }
    app_data_dir().join("downloads")
}

pub fn settings_path() -> PathBuf {
    app_data_dir().join("settings.json")
}

pub fn auth_secret_path() -> PathBuf {
    app_data_dir().join("auth.bin")
}

pub fn thumb_cache_dir() -> PathBuf {
    let dir = app_data_dir().join("thumb_cache");
    let _ = fs::create_dir_all(&dir);
    dir
}

impl AppSettings {
    pub fn load() -> Self {
        let path = settings_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(mut parsed) = serde_json::from_str::<AppSettings>(&raw) {
                // Ensure all KeybindAction entries exist even across upgrades
                let defaults = default_keybinds();
                for (action, entry) in defaults {
                    parsed.keybinds.entry(action).or_insert(entry);
                }
                if parsed.download_dir.as_os_str().is_empty() {
                    parsed.download_dir = default_download_dir();
                }
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = settings_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed creating config dir: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Failed serializing settings: {e}"))?;
        // Atomic write via temp file to prevent corruption on power loss
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json).map_err(|e| format!("Failed writing temp settings: {e}"))?;
        fs::rename(&tmp, &path).map_err(|e| format!("Failed replacing settings file: {e}"))?;
        Ok(())
    }

    pub fn push_recent_search(&mut self, query: &str) {
        let q = query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.recent_searches.retain(|x| !x.eq_ignore_ascii_case(&q));
        self.recent_searches.insert(0, q);
        self.recent_searches.truncate(12);
    }
}

/// Encrypted credential payload stored on disk via Windows DPAPI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredCredentials {
    pub cookie_header: String,
    pub auth_user_index: u8,
}

pub fn save_credentials(creds: &StoredCredentials) -> Result<(), String> {
    let path = auth_secret_path();
    let json = serde_json::to_vec(creds).map_err(|e| format!("Serialize creds failed: {e}"))?;
    let protected = dpapi_protect(&json)?;
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(&path, protected).map_err(|e| format!("Failed saving credentials: {e}"))
}

pub fn load_credentials() -> Option<StoredCredentials> {
    let path = auth_secret_path();
    let bytes = fs::read(&path).ok()?;
    let decrypted = dpapi_unprotect(&bytes).ok()?;
    serde_json::from_slice(&decrypted).ok()
}

pub fn clear_credentials() {
    let path = auth_secret_path();
    let _ = fs::remove_file(path);
}

#[cfg(windows)]
fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let mut in_blob = CRYPT_INTEGER_BLOB {
        cbData: plaintext.len() as u32,
        pbData: plaintext.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    let ok = unsafe {
        CryptProtectData(
            &mut in_blob,
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Err("Win32 CryptProtectData failed".to_string());
    }
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
    let result = slice.to_vec();
    unsafe {
        LocalFree(out_blob.pbData as _);
    }
    Ok(result)
}

#[cfg(windows)]
fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let mut in_blob = CRYPT_INTEGER_BLOB {
        cbData: ciphertext.len() as u32,
        pbData: ciphertext.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    let ok = unsafe {
        CryptUnprotectData(
            &mut in_blob,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Err("Win32 CryptUnprotectData failed".to_string());
    }
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
    let result = slice.to_vec();
    unsafe {
        LocalFree(out_blob.pbData as _);
    }
    Ok(result)
}

#[cfg(not(windows))]
fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    Ok(plaintext.to_vec())
}

#[cfg(not(windows))]
fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    Ok(ciphertext.to_vec())
}

/// Open a URL or directory in the OS shell without extra dependencies.
pub fn open_in_shell(target: &str) {
    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let op: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
        let file: Vec<u16> = OsStr::new(target).encode_wide().chain(Some(0)).collect();
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }
    let _ = target;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_combo_display_formats_modifiers_cleanly() {
        let combo = KeyCombo {
            ctrl: true,
            alt: true,
            shift: false,
            win: false,
            vk: 0x27,
            key_name: "Right".into(),
        };
        assert_eq!(combo.display(), "Ctrl + Alt + Right");
    }

    #[test]
    fn settings_serialize_roundtrip() {
        let mut s = AppSettings::default();
        s.volume = 0.65;
        s.offline_mode = true;
        s.popup.duration_secs = 6.0;
        s.global_keybinds_enabled = true;
        let json = serde_json::to_string(&s).expect("serialize");
        let parsed: AppSettings = serde_json::from_str(&json).expect("deserialize");
        assert!((parsed.volume - 0.65).abs() < 1e-5);
        assert!(parsed.offline_mode);
        assert_eq!(parsed.popup.duration_secs, 6.0);
        assert!(parsed.global_keybinds_enabled);
    }

    #[test]
    fn dpapi_roundtrip_encrypts_and_decrypts() {
        let secret = b"SAPISID=secret_value_123; SID=abc";
        let enc = dpapi_protect(secret).expect("dpapi protect");
        assert_ne!(enc.as_slice(), secret);
        let dec = dpapi_unprotect(&enc).expect("dpapi unprotect");
        assert_eq!(dec.as_slice(), secret);
    }
}
