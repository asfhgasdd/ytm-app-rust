use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Core representation of a playable track (online YouTube Music or local offline download).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Track {
    pub video_id: String,
    pub title: String,
    pub artists: Vec<String>,
    #[serde(default)]
    pub artist_browse_id: Option<String>,
    pub album: Option<String>,
    pub album_browse_id: Option<String>,
    pub duration_secs: Option<u64>,
    pub duration_text: Option<String>,
    pub thumbnail_url: Option<String>,
    pub is_explicit: bool,
    pub is_liked: Option<bool>,
    #[serde(default)]
    pub is_disliked: Option<bool>,
    /// Populated when this track is available offline on disk.
    #[serde(default)]
    pub local_audio_path: Option<PathBuf>,
    #[serde(default)]
    pub local_thumb_path: Option<PathBuf>,
    #[serde(default)]
    pub file_size_bytes: Option<u64>,
    #[serde(default)]
    pub audio_format: Option<String>,
}

impl Track {
    pub fn artist_display(&self) -> String {
        if self.artists.is_empty() {
            "Unknown Artist".to_string()
        } else {
            self.artists.join(", ")
        }
    }

    pub fn duration_display(&self) -> String {
        if let Some(secs) = self.duration_secs {
            format_duration(secs)
        } else if let Some(ref text) = self.duration_text {
            text.clone()
        } else {
            "--:--".to_string()
        }
    }

    pub fn is_offline_available(&self) -> bool {
        self.local_audio_path
            .as_ref()
            .map(|p| p.exists())
            .unwrap_or(false)
    }
}

/// Format seconds as `m:ss` or `h:mm:ss`.
pub fn format_duration(total_secs: u64) -> String {
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

/// Parse `"3:45"` or `"1:02:15"` into seconds.
pub fn parse_duration_text(text: &str) -> Option<u64> {
    let parts: Vec<u64> = text
        .trim()
        .split(':')
        .map(|p| p.trim().parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    match parts.as_slice() {
        [m, s] => Some(m * 60 + s),
        [h, m, s] => Some(h * 3600 + m * 60 + s),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum RankTrend {
    #[default]
    None,
    Up,
    Down,
    Neutral,
}

/// An item displayed on Home/Explore/Library shelves.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShelfItem {
    pub title: String,
    pub subtitle: String,
    pub thumbnail_url: Option<String>,
    pub kind: ShelfItemKind,
    #[serde(default)]
    pub is_widescreen: bool,
    #[serde(default)]
    pub is_circle: bool,
    #[serde(default)]
    pub rank: Option<String>,
    #[serde(default)]
    pub rank_trend: RankTrend,
}

impl ShelfItem {
    pub fn simple(
        title: String,
        subtitle: String,
        thumbnail_url: Option<String>,
        kind: ShelfItemKind,
    ) -> Self {
        let is_circle = matches!(kind, ShelfItemKind::Artist { .. });
        Self {
            title,
            subtitle,
            thumbnail_url,
            kind,
            is_widescreen: false,
            is_circle,
            rank: None,
            rank_trend: RankTrend::None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ShelfItemKind {
    Track(Track),
    Playlist { browse_id: String, playlist_id: Option<String> },
    Album { browse_id: String },
    Artist { browse_id: String },
    Category {
        browse_id: String,
        params: Option<String>,
        stripe_rgb: Option<[u8; 3]>,
        icon_type: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum ShelfLayout {
    #[default]
    Carousel,
    CompactColumns,
    NavCards,
    MoodGrid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shelf {
    pub title: String,
    #[serde(default)]
    pub strapline: Option<String>,
    #[serde(default)]
    pub header_thumbnail_url: Option<String>,
    #[serde(default)]
    pub more_label: Option<String>,
    #[serde(default)]
    pub more_browse_id: Option<String>,
    #[serde(default)]
    pub layout: ShelfLayout,
    #[serde(default)]
    pub rows_per_column: usize,
    pub items: Vec<ShelfItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MoodChip {
    pub label: String,
    pub browse_id: String,
    pub params: String,
    pub is_selected: bool,
}

#[derive(Debug, Clone, Default)]
pub struct HomePage {
    pub chips: Vec<MoodChip>,
    pub shelves: Vec<Shelf>,
    pub continuation: Option<String>,
    pub backdrop_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SearchResults {
    pub query: String,
    pub top_result: Option<ShelfItem>,
    pub tracks: Vec<Track>,
    pub playlists: Vec<ShelfItem>,
    pub albums: Vec<ShelfItem>,
    pub artists: Vec<ShelfItem>,
}

/// Instant search-as-you-type suggestions (autocomplete queries + rich song/album/video matches).
#[derive(Debug, Clone, Default)]
pub struct SearchSuggestions {
    pub query: String,
    pub queries: Vec<String>,
    pub items: Vec<ShelfItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchFilter {
    All,
    Songs,
    Videos,
    Albums,
    Playlists,
    Artists,
    Profiles,
    Podcasts,
}

impl SearchFilter {
    pub fn label(self) -> &'static str {
        match self {
            SearchFilter::All => "Top",
            SearchFilter::Songs => "Songs",
            SearchFilter::Videos => "Videos",
            SearchFilter::Albums => "Albums",
            SearchFilter::Playlists => "Community playlists",
            SearchFilter::Artists => "Artists",
            SearchFilter::Profiles => "Profiles",
            SearchFilter::Podcasts => "Podcasts",
        }
    }

    /// Innertube WEB_REMIX search filter `params`.
    pub fn innertube_params(self) -> Option<&'static str> {
        match self {
            SearchFilter::All => None,
            SearchFilter::Songs => Some("EgWKAQIIAWoMEAMQBBAJEAoQBRAV"),
            SearchFilter::Videos => Some("EgWKAQIQAWoMEAMQBBAJEAoQBRAV"),
            SearchFilter::Albums => Some("EgWKAQIYAWoMEAMQBBAJEAoQBRAV"),
            SearchFilter::Playlists => Some("EgeKAQQoAEABagwQAxAEEAkQChAFEBU%3D"),
            SearchFilter::Artists => Some("EgWKAQIgAWoMEAMQBBAJEAoQBRAV"),
            SearchFilter::Profiles => Some("EgWKAQJYAWoMEAMQBBAJEAoQBRAV"),
            SearchFilter::Podcasts => Some("EgWKAQJQAWoMEAMQBBAJEAoQBRAV"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistDetail {
    pub browse_id: String,
    pub title: String,
    pub subtitle: String,
    pub description: Option<String>,
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub local_thumb_path: Option<PathBuf>,
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub is_album: bool,
    #[serde(default)]
    pub artist_name: Option<String>,
    #[serde(default)]
    pub artist_browse_id: Option<String>,
    #[serde(default)]
    pub artist_avatar_url: Option<String>,
    #[serde(default)]
    pub related_shelves: Vec<Shelf>,
}

/// Full desktop YouTube Music Artist / Profile page (`UC...` / `MPLA...`).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ArtistDetail {
    pub browse_id: String,
    pub name: String,
    pub subtitle: String,
    pub description: Option<String>,
    pub banner_url: Option<String>,
    pub avatar_url: Option<String>,
    pub channel_id: Option<String>,
    pub subscriber_count: Option<String>,
    pub subscribed: bool,
    pub shuffle_playlist_id: Option<String>,
    pub radio_playlist_id: Option<String>,
    pub top_songs: Vec<Track>,
    pub top_songs_browse_id: Option<String>,
    pub shelves: Vec<Shelf>,
}

/// Now Playing `RELATED` tab data (`MPTRt_...` browse endpoint).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TrackRelated {
    pub video_id: String,
    pub shelves: Vec<Shelf>,
    pub about_title: Option<String>,
    pub about_description: Option<String>,
    pub about_source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflinePlaylist {
    pub browse_id: String,
    pub title: String,
    pub subtitle: String,
    pub description: Option<String>,
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub local_thumb_path: Option<PathBuf>,
    pub track_video_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LibraryData {
    pub landing_items: Vec<ShelfItem>,
    pub liked_tracks: Vec<Track>,
    pub playlists: Vec<ShelfItem>,
    pub albums: Vec<ShelfItem>,
    pub artists: Vec<ShelfItem>,
    pub history_tracks: Vec<Track>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimedLyricLine {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TrackLyrics {
    pub video_id: String,
    pub plain_text: Option<String>,
    pub synced_lines: Vec<TimedLyricLine>,
    pub source: Option<String>,
}

impl TrackLyrics {
    pub fn is_empty(&self) -> bool {
        self.synced_lines.is_empty()
            && self
                .plain_text
                .as_deref()
                .map(|s| s.trim().is_empty())
                .unwrap_or(true)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountInfo {
    pub name: String,
    pub handle: Option<String>,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
    pub auth_user_index: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn cycle(self) -> Self {
        match self {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_format_and_parse_roundtrip() {
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(225), "3:45");
        assert_eq!(format_duration(3725), "1:02:05");
        assert_eq!(parse_duration_text("3:45"), Some(225));
        assert_eq!(parse_duration_text("1:02:05"), Some(3725));
        assert_eq!(parse_duration_text("invalid"), None);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AudioQuality {
    #[default]
    High,
    Medium,
    Low,
}

impl AudioQuality {
    pub fn label(self) -> &'static str {
        match self {
            AudioQuality::High => "High (160 kbps Opus / 128 kbps AAC)",
            AudioQuality::Medium => "Medium (128 kbps AAC)",
            AudioQuality::Low => "Low / Data Saver (48-64 kbps)",
        }
    }
}

/// Resolved audio stream returned by Innertube player.
#[derive(Debug, Clone)]
pub struct ResolvedStream {
    pub url: String,
    pub mime_type: String,
    pub itag: u32,
    pub bitrate: u64,
    pub content_length: Option<u64>,
    pub duration_ms: Option<u64>,
    pub loudness_db: Option<f32>,
    pub user_agent: String,
    pub extension: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum VideoQuality {
    /// Highest available up to 4K (2160p).
    #[default]
    Auto,
    Uhd2160p,
    Qhd1440p,
    Fhd1080p,
    Hd720p,
    Sd480p,
}

impl VideoQuality {
    pub fn max_height(self) -> u32 {
        match self {
            VideoQuality::Auto | VideoQuality::Uhd2160p => 2160,
            VideoQuality::Qhd1440p => 1440,
            VideoQuality::Fhd1080p => 1080,
            VideoQuality::Hd720p => 720,
            VideoQuality::Sd480p => 480,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            VideoQuality::Auto => "Auto (up to 4K)",
            VideoQuality::Uhd2160p => "2160p 4K",
            VideoQuality::Qhd1440p => "1440p QHD",
            VideoQuality::Fhd1080p => "1080p HD",
            VideoQuality::Hd720p => "720p",
            VideoQuality::Sd480p => "480p",
        }
    }

    pub fn short_badge(height: u32) -> String {
        match height {
            2100.. => "4K".to_string(),
            1400..=2099 => "1440p".to_string(),
            1000..=1399 => "1080p".to_string(),
            700..=999 => "720p".to_string(),
            450..=699 => "480p".to_string(),
            h if h > 0 => format!("{h}p"),
            _ => "HD".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Vp9,
    Av1,
}

impl VideoCodec {
    pub fn label(self) -> &'static str {
        match self {
            VideoCodec::H264 => "H.264",
            VideoCodec::Vp9 => "VP9",
            VideoCodec::Av1 => "AV1",
        }
    }
}

/// Resolved video stream returned by Innertube player for `Video` mode (H.264, VP9, or AV1 up to 4K).
#[derive(Debug, Clone)]
pub struct ResolvedVideoStream {
    pub url: String,
    pub user_agent: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    #[allow(dead_code)]
    pub itag: u32,
    pub codec: VideoCodec,
    pub content_length: Option<u64>,
}

impl ResolvedVideoStream {
    pub fn resolution_badge(&self) -> String {
        let base = VideoQuality::short_badge(self.height);
        if self.fps >= 50 {
            format!("{base}60")
        } else {
            base
        }
    }
}

/// All playable direct video streams for a track, sorted from highest quality (up to 4K) down.
#[derive(Debug, Clone)]
pub struct VideoStreamBundle {
    pub streams: Vec<ResolvedVideoStream>,
}

impl VideoStreamBundle {
    /// Return candidates ordered for playback at `preferred` quality (highest matching quality first,
    /// then lower fallbacks so hardware/codec fallbacks always succeed).
    pub fn ordered_candidates(&self, preferred: VideoQuality) -> Vec<ResolvedVideoStream> {
        let max_h = preferred.max_height();
        let mut eligible: Vec<ResolvedVideoStream> = self
            .streams
            .iter()
            .filter(|s| s.height <= max_h + 60)
            .cloned()
            .collect();
        if eligible.is_empty() {
            eligible = self.streams.clone();
        }
        eligible
    }

    /// Distinct available heights (descending, e.g. `[2160, 1440, 1080, 720, 480]`).
    pub fn available_heights(&self) -> Vec<u32> {
        let mut hs: Vec<u32> = self.streams.iter().map(|s| s.height).collect();
        hs.sort_unstable_by(|a, b| b.cmp(a));
        hs.dedup();
        hs
    }
}

#[derive(Debug, Clone)]
pub enum DownloadStatus {
    Queued,
    Downloading { downloaded: u64, total: Option<u64> },
    Completed,
    Failed(String),
}
