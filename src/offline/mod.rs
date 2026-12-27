use crate::model::{AudioQuality, DownloadStatus, OfflinePlaylist, PlaylistDetail, Track};
use crate::ytmusic::YtMusicClient;
use crossbeam_channel::{unbounded, Receiver, Sender};
use futures_util::StreamExt;
use parking_lot::RwLock;
use reqwest::header::{ACCEPT_ENCODING, CONTENT_RANGE, RANGE, USER_AGENT};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

const DOWNLOAD_CHUNK_SIZE: u64 = 512 * 1024; // 512 KB chunks avoid YouTube single-GET throttling & resets
const MAX_CONCURRENT_DOWNLOADS: usize = 3;
const CHUNK_MAX_ATTEMPTS: usize = 4;

#[derive(Debug, Clone)]
pub enum OfflineEvent {
    Progress {
        #[allow(dead_code)]
        video_id: String,
        status: DownloadStatus,
    },
    CatalogChanged,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct OfflineCatalog {
    tracks: Vec<Track>,
    #[serde(default)]
    playlists: Vec<OfflinePlaylist>,
}

/// Manages offline downloaded songs, playlists, cover art caching, and local catalog persistence.
#[derive(Clone)]
pub struct OfflineManager {
    download_dir: Arc<RwLock<PathBuf>>,
    tracks: Arc<RwLock<Vec<Track>>>,
    playlists: Arc<RwLock<Vec<OfflinePlaylist>>>,
    active_downloads: Arc<RwLock<HashMap<String, DownloadStatus>>>,
    event_tx: Sender<OfflineEvent>,
    event_rx: Receiver<OfflineEvent>,
    download_sem: Arc<Semaphore>,
    download_http: reqwest::Client,
}

impl OfflineManager {
    pub fn new(download_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&download_dir);
        let (event_tx, event_rx) = unbounded();
        // Dedicated download HTTP client: per-read idle timeout instead of a 20s total cap,
        // so large/long tracks never fail mid-stream with "error decoding response body".
        let download_http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(20))
            .pool_max_idle_per_host(6)
            .build()
            .expect("Failed creating offline download HTTP client");
        let mgr = Self {
            download_dir: Arc::new(RwLock::new(download_dir)),
            tracks: Arc::new(RwLock::new(Vec::new())),
            playlists: Arc::new(RwLock::new(Vec::new())),
            active_downloads: Arc::new(RwLock::new(HashMap::new())),
            event_tx,
            event_rx,
            download_sem: Arc::new(Semaphore::new(MAX_CONCURRENT_DOWNLOADS)),
            download_http,
        };
        mgr.reload_catalog();
        mgr
    }

    pub fn set_download_dir(&self, dir: PathBuf) {
        let _ = fs::create_dir_all(&dir);
        *self.download_dir.write() = dir;
        self.reload_catalog();
    }

    pub fn download_dir(&self) -> PathBuf {
        self.download_dir.read().clone()
    }

    pub fn try_recv_event(&self) -> Option<OfflineEvent> {
        self.event_rx.try_recv().ok()
    }

    pub fn list_tracks(&self) -> Vec<Track> {
        self.tracks.read().clone()
    }

    pub fn list_playlists(&self) -> Vec<OfflinePlaylist> {
        self.playlists.read().clone()
    }

    /// Reconstruct a downloaded playlist as a full `PlaylistDetail` in its exact original track order.
    pub fn get_offline_playlist_detail(&self, browse_id: &str) -> Option<PlaylistDetail> {
        let pl = self
            .playlists
            .read()
            .iter()
            .find(|p| p.browse_id == browse_id)
            .cloned()?;
        let all_tracks = self.tracks.read();
        let mut tracks = Vec::with_capacity(pl.track_video_ids.len());
        for vid in &pl.track_video_ids {
            if let Some(t) = all_tracks
                .iter()
                .find(|t| &t.video_id == vid && t.is_offline_available())
            {
                tracks.push(t.clone());
            }
        }
        Some(PlaylistDetail {
            browse_id: pl.browse_id,
            title: pl.title,
            subtitle: pl.subtitle,
            description: pl.description,
            thumbnail_url: pl.thumbnail_url,
            local_thumb_path: pl.local_thumb_path,
            tracks,
            is_album: false,
            artist_name: None,
            artist_browse_id: None,
            artist_avatar_url: None,
            related_shelves: Vec::new(),
        })
    }

    pub fn downloaded_track_count_for_playlist(&self, pl: &OfflinePlaylist) -> usize {
        let all_tracks = self.tracks.read();
        pl.track_video_ids
            .iter()
            .filter(|vid| {
                all_tracks
                    .iter()
                    .any(|t| &t.video_id == *vid && t.is_offline_available())
            })
            .count()
    }

    pub fn delete_playlist(&self, browse_id: &str) {
        let removed = {
            let mut list = self.playlists.write();
            if let Some(pos) = list.iter().position(|p| p.browse_id == browse_id) {
                Some(list.remove(pos))
            } else {
                None
            }
        };
        if let Some(pl) = removed {
            if let Some(tp) = pl.local_thumb_path {
                let _ = fs::remove_file(tp);
            }
            let _ = self.save_catalog();
            let _ = self.event_tx.send(OfflineEvent::CatalogChanged);
        }
    }

    /// Save playlist metadata (so it immediately shows up under Downloads -> Playlists),
    /// cache its cover art locally, and download all tracks in the playlist.
    pub fn start_download_playlist(
        &self,
        rt: &tokio::runtime::Handle,
        client: YtMusicClient,
        detail: PlaylistDetail,
        quality: AudioQuality,
        prefer_m4a: bool,
    ) -> usize {
        let existing_thumb = self
            .playlists
            .read()
            .iter()
            .find(|p| p.browse_id == detail.browse_id)
            .and_then(|p| p.local_thumb_path.clone())
            .filter(|p| p.exists());

        let offline_pl = OfflinePlaylist {
            browse_id: detail.browse_id.clone(),
            title: detail.title.clone(),
            subtitle: detail.subtitle.clone(),
            description: detail.description.clone(),
            thumbnail_url: detail.thumbnail_url.clone(),
            local_thumb_path: existing_thumb.or(detail.local_thumb_path.clone()),
            track_video_ids: detail.tracks.iter().map(|t| t.video_id.clone()).collect(),
        };

        {
            let mut list = self.playlists.write();
            list.retain(|p| p.browse_id != offline_pl.browse_id);
            list.insert(0, offline_pl.clone());
        }
        let _ = self.save_catalog();
        let _ = self.event_tx.send(OfflineEvent::CatalogChanged);

        // Cache playlist cover art locally so it renders crisply in Offline Mode too
        if let Some(thumb_url) = detail.thumbnail_url.clone() {
            let mgr = self.clone();
            let bid = detail.browse_id.clone();
            rt.spawn(async move {
                if let Ok(resp) = mgr.download_http.get(&thumb_url).send().await {
                    if resp_ok_bytes(&resp) {
                        if let Ok(bytes) = resp.bytes().await {
                            let tp = mgr
                                .covers_dir()
                                .join(format!("pl_{}.img", sanitize_filename(&bid)));
                            if fs::write(&tp, &bytes).is_ok() {
                                {
                                    let mut list = mgr.playlists.write();
                                    if let Some(p) = list.iter_mut().find(|p| p.browse_id == bid) {
                                        p.local_thumb_path = Some(tp);
                                    }
                                }
                                let _ = mgr.save_catalog();
                                let _ = mgr.event_tx.send(OfflineEvent::CatalogChanged);
                            }
                        }
                    }
                }
            });
        }

        let mut queued = 0usize;
        for track in detail.tracks {
            if !self.is_downloaded(&track.video_id) {
                self.start_download(rt, client.clone(), track, quality, prefer_m4a);
                queued += 1;
            }
        }
        queued
    }

    pub fn get_offline_track(&self, video_id: &str) -> Option<Track> {
        self.tracks
            .read()
            .iter()
            .find(|t| t.video_id == video_id && t.is_offline_available())
            .cloned()
    }

    pub fn is_downloaded(&self, video_id: &str) -> bool {
        self.get_offline_track(video_id).is_some()
    }

    pub fn download_status(&self, video_id: &str) -> Option<DownloadStatus> {
        self.active_downloads.read().get(video_id).cloned()
    }

    pub fn active_download_count(&self) -> usize {
        self.active_downloads
            .read()
            .values()
            .filter(|s| matches!(s, DownloadStatus::Queued | DownloadStatus::Downloading { .. }))
            .count()
    }

    pub fn total_storage_bytes(&self) -> u64 {
        self.tracks
            .read()
            .iter()
            .filter_map(|t| t.file_size_bytes)
            .sum()
    }

    fn catalog_path(&self) -> PathBuf {
        self.download_dir().join("catalog.json")
    }

    fn covers_dir(&self) -> PathBuf {
        let d = self.download_dir().join(".covers");
        let _ = fs::create_dir_all(&d);
        d
    }

    /// Reload catalog from `catalog.json`, verify files exist, and also discover any
    /// loose local audio files placed inside the downloads directory.
    pub fn reload_catalog(&self) {
        let dir = self.download_dir();
        let _ = fs::create_dir_all(&dir);

        let parsed_catalog = fs::read_to_string(self.catalog_path())
            .ok()
            .and_then(|s| serde_json::from_str::<OfflineCatalog>(&s).ok())
            .unwrap_or_default();

        let mut loaded = parsed_catalog.tracks;
        let mut loaded_playlists = parsed_catalog.playlists;
        for pl in &mut loaded_playlists {
            if let Some(ref p) = pl.local_thumb_path {
                if !p.exists() {
                    pl.local_thumb_path = None;
                }
            }
        }

        // Keep only entries whose audio file still exists on disk
        loaded.retain(|t| t.is_offline_available());

        // Scan for any user-added local audio files (mp3/m4a/flac/ogg/wav/webm) not yet indexed
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase())
                    .unwrap_or_default();
                if !matches!(ext.as_str(), "m4a" | "webm" | "mp3" | "flac" | "ogg" | "wav") {
                    continue;
                }
                let already = loaded
                    .iter()
                    .any(|t| t.local_audio_path.as_ref() == Some(&path));
                if !already {
                    let stem = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Local Track")
                        .to_string();
                    let size = fs::metadata(&path).ok().map(|m| m.len());
                    loaded.push(Track {
                        video_id: format!("local_{}", sanitize_filename(&stem)),
                        title: stem,
                        artists: vec!["Local File".to_string()],
                        artist_browse_id: None,
                        album: Some("Local Downloads".to_string()),
                        album_browse_id: None,
                        duration_secs: None,
                        duration_text: None,
                        thumbnail_url: None,
                        is_explicit: false,
                        is_liked: None,
                        is_disliked: None,
                        local_audio_path: Some(path),
                        local_thumb_path: None,
                        file_size_bytes: size,
                        audio_format: Some(ext.to_ascii_uppercase()),
                    });
                }
            }
        }

        *self.tracks.write() = loaded;
        *self.playlists.write() = loaded_playlists;
        let _ = self.save_catalog();
    }

    fn save_catalog(&self) -> Result<(), String> {
        let catalog = OfflineCatalog {
            tracks: self.tracks.read().clone(),
            playlists: self.playlists.read().clone(),
        };
        let path = self.catalog_path();
        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_string_pretty(&catalog)
            .map_err(|e| format!("Serialize offline catalog failed: {e}"))?;
        fs::write(&tmp, json).map_err(|e| format!("Write offline catalog failed: {e}"))?;
        fs::rename(&tmp, &path).map_err(|e| format!("Replace offline catalog failed: {e}"))?;
        Ok(())
    }

    /// Delete a downloaded track and its cached cover art.
    pub fn delete_track(&self, video_id: &str) {
        let removed = {
            let mut list = self.tracks.write();
            if let Some(pos) = list.iter().position(|t| t.video_id == video_id) {
                Some(list.remove(pos))
            } else {
                None
            }
        };
        if let Some(track) = removed {
            if let Some(p) = track.local_audio_path {
                let _ = fs::remove_file(p);
            }
            if let Some(tp) = track.local_thumb_path {
                let _ = fs::remove_file(tp);
            }
            let _ = self.save_catalog();
            let _ = self.event_tx.send(OfflineEvent::CatalogChanged);
        }
    }

    /// Queue an asynchronous background download of a YouTube Music track + its cover art.
    pub fn start_download(
        &self,
        rt: &tokio::runtime::Handle,
        client: YtMusicClient,
        track: Track,
        quality: AudioQuality,
        prefer_m4a: bool,
    ) {
        if self.is_downloaded(&track.video_id) {
            return;
        }
        {
            let mut active = self.active_downloads.write();
            if matches!(
                active.get(&track.video_id),
                Some(DownloadStatus::Queued | DownloadStatus::Downloading { .. })
            ) {
                return;
            }
            active.insert(track.video_id.clone(), DownloadStatus::Queued);
        }
        let _ = self.event_tx.send(OfflineEvent::Progress {
            video_id: track.video_id.clone(),
            status: DownloadStatus::Queued,
        });

        let mgr = self.clone();
        rt.spawn(async move {
            let vid = track.video_id.clone();
            match mgr
                .download_track_inner(&client, track, quality, prefer_m4a)
                .await
            {
                Ok(saved_track) => {
                    {
                        let mut list = mgr.tracks.write();
                        list.retain(|t| t.video_id != saved_track.video_id);
                        list.insert(0, saved_track);
                    }
                    let _ = mgr.save_catalog();
                    mgr.active_downloads
                        .write()
                        .insert(vid.clone(), DownloadStatus::Completed);
                    let _ = mgr.event_tx.send(OfflineEvent::Progress {
                        video_id: vid,
                        status: DownloadStatus::Completed,
                    });
                    let _ = mgr.event_tx.send(OfflineEvent::CatalogChanged);
                }
                Err(err) => {
                    log::error!("Download failed for {vid}: {err}");
                    mgr.active_downloads
                        .write()
                        .insert(vid.clone(), DownloadStatus::Failed(err.clone()));
                    let _ = mgr.event_tx.send(OfflineEvent::Progress {
                        video_id: vid,
                        status: DownloadStatus::Failed(err),
                    });
                }
            }
        });
    }

    async fn download_track_inner(
        &self,
        client: &YtMusicClient,
        mut track: Track,
        quality: AudioQuality,
        prefer_m4a: bool,
    ) -> Result<Track, String> {
        let _permit = self
            .download_sem
            .acquire()
            .await
            .map_err(|_| "Download queue closed".to_string())?;

        let mut stream = client
            .resolve_audio_stream(&track.video_id, quality, prefer_m4a)
            .await?;

        let dir = self.download_dir();
        let _ = fs::create_dir_all(&dir);

        let base_name = format!(
            "{} - {} [{}]",
            sanitize_filename(&track.title),
            sanitize_filename(&track.artist_display()),
            sanitize_filename(&track.video_id)
        );
        let part_path = dir.join(format!("{base_name}.download.part"));

        let dl_res = self
            .download_stream_to_part(
                client,
                &track.video_id,
                quality,
                prefer_m4a,
                &mut stream,
                &part_path,
            )
            .await;

        let downloaded = match dl_res {
            Ok(bytes) => bytes,
            Err(e) => {
                let _ = fs::remove_file(&part_path);
                return Err(e);
            }
        };

        let final_path = dir.join(format!("{base_name}.{}", stream.extension));
        let _ = fs::remove_file(&final_path);
        fs::rename(&part_path, &final_path)
            .map_err(|e| format!("Failed finalizing downloaded file: {e}"))?;

        // Also download cover thumbnail locally so Offline Mode shows crisp album art
        let mut local_thumb_path = None;
        if let Some(ref thumb_url) = track.thumbnail_url {
            if let Ok(tresp) = self.download_http.get(thumb_url).send().await {
                if resp_ok_bytes(&tresp) {
                    if let Ok(bytes) = tresp.bytes().await {
                        let tp = self
                            .covers_dir()
                            .join(format!("{}.img", sanitize_filename(&track.video_id)));
                        if fs::write(&tp, &bytes).is_ok() {
                            local_thumb_path = Some(tp);
                        }
                    }
                }
            }
        }

        if track.duration_secs.is_none() {
            track.duration_secs = stream.duration_ms.map(|ms| ms / 1000);
        }
        track.local_audio_path = Some(final_path);
        track.local_thumb_path = local_thumb_path;
        track.file_size_bytes = Some(downloaded);
        track.audio_format = Some(format!(
            "{} {}k",
            stream.extension.to_ascii_uppercase(),
            stream.bitrate / 1000
        ));
        Ok(track)
    }

    /// Download audio stream reliably via 512 KB HTTP Range chunks with per-chunk retry
    /// and automatic URL re-resolution on 403/410. Avoids YouTube's single-GET throttling
    /// and mid-stream HTTP/2 resets ("error decoding response body").
    async fn download_stream_to_part(
        &self,
        client: &YtMusicClient,
        video_id: &str,
        quality: AudioQuality,
        prefer_m4a: bool,
        stream: &mut crate::model::ResolvedStream,
        part_path: &std::path::Path,
    ) -> Result<u64, String> {
        let mut file =
            fs::File::create(part_path).map_err(|e| format!("Create download file failed: {e}"))?;

        let mut total: Option<u64> = stream.content_length;
        let mut offset: u64 = 0;
        let mut last_notified: u64 = 0;
        let mut url_refreshes: usize = 0;

        loop {
            if let Some(t) = total {
                if t > 0 && offset >= t {
                    break;
                }
            }

            let end_inclusive = match total {
                Some(t) if t > 0 => (offset + DOWNLOAD_CHUNK_SIZE - 1).min(t - 1),
                _ => offset + DOWNLOAD_CHUNK_SIZE - 1,
            };
            let range_hdr = format!("bytes={offset}-{end_inclusive}");

            let mut chunk_bytes: Option<(reqwest::StatusCode, Option<u64>, Vec<u8>)> = None;
            let mut last_err = String::new();

            for attempt in 0..CHUNK_MAX_ATTEMPTS {
                if attempt > 0 {
                    tokio::time::sleep(Duration::from_millis(250 * (attempt as u64))).await;
                }

                let resp = match self
                    .download_http
                    .get(&stream.url)
                    .header(USER_AGENT, &stream.user_agent)
                    .header(ACCEPT_ENCODING, "identity")
                    .header(RANGE, &range_hdr)
                    .send()
                    .await
                {
                    Ok(r) => r,
                    Err(e) => {
                        last_err = format!("Download request failed: {e}");
                        continue;
                    }
                };

                let status = resp.status();
                if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
                    // Already reached EOF cleanly
                    chunk_bytes = Some((status, total, Vec::new()));
                    break;
                }

                if (status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::GONE)
                    && url_refreshes < 1
                {
                    // Stream URL expired mid-batch — re-resolve once with matching container!
                    url_refreshes += 1;
                    let want_m4a = stream.extension == "m4a";
                    if let Ok(fresh) = client
                        .resolve_audio_stream(video_id, quality, want_m4a)
                        .await
                    {
                        if fresh.extension == stream.extension {
                            *stream = fresh;
                            if total.is_none() {
                                total = stream.content_length;
                            }
                            continue;
                        }
                    }
                    last_err = format!("Download HTTP error {status}");
                    break;
                }

                if !status.is_success() {
                    last_err = format!("Download HTTP error {status}");
                    if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                        continue;
                    }
                    break;
                }

                let parsed_total = resp
                    .headers()
                    .get(CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(parse_content_range_total)
                    .or_else(|| {
                        if status == reqwest::StatusCode::OK {
                            resp.content_length()
                        } else {
                            None
                        }
                    });

                // If server ignored Range and returned 200 OK on chunk 0, stream directly to file
                if status == reqwest::StatusCode::OK && offset == 0 {
                    if parsed_total.is_some() {
                        total = parsed_total;
                    }
                    let mut byte_stream = resp.bytes_stream();
                    let mut streamed: u64 = 0;
                    let mut stream_ok = true;
                    while let Some(part) = byte_stream.next().await {
                        match part {
                            Ok(b) => {
                                file.write_all(&b)
                                    .map_err(|e| format!("Disk write error: {e}"))?;
                                streamed += b.len() as u64;
                                if streamed.saturating_sub(last_notified) >= 64 * 1024
                                    || Some(streamed) == total
                                {
                                    last_notified = streamed;
                                    self.emit_progress(video_id, streamed, total);
                                }
                            }
                            Err(e) => {
                                last_err = format!("Stream read error: {e}");
                                stream_ok = false;
                                break;
                            }
                        }
                    }
                    if stream_ok && streamed > 0 {
                        file.flush().map_err(|e| format!("Flush error: {e}"))?;
                        self.emit_progress(video_id, streamed, Some(streamed));
                        return Ok(streamed);
                    }
                    // Reset file if retrying after partial 200 failure
                    file = fs::File::create(part_path)
                        .map_err(|e| format!("Recreate download file failed: {e}"))?;
                    continue;
                }

                match resp.bytes().await {
                    Ok(b) => {
                        chunk_bytes = Some((status, parsed_total, b.to_vec()));
                        break;
                    }
                    Err(e) => {
                        last_err = format!("Chunk read error: {e}");
                        continue;
                    }
                }
            }

            let Some((status, parsed_total, bytes)) = chunk_bytes else {
                // One last fallback: if the preferred container failed at offset 0, try the alternate container!
                if offset == 0 && url_refreshes == 0 {
                    url_refreshes += 1;
                    if let Ok(alt) = client
                        .resolve_audio_stream(video_id, quality, !prefer_m4a)
                        .await
                    {
                        *stream = alt;
                        total = stream.content_length;
                        continue;
                    }
                }
                return Err(if last_err.is_empty() {
                    "Download failed".to_string()
                } else {
                    last_err
                });
            };

            if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE || bytes.is_empty() {
                break;
            }

            if let Some(t) = parsed_total {
                total = Some(t);
            }

            file.write_all(&bytes)
                .map_err(|e| format!("Disk write error: {e}"))?;
            offset += bytes.len() as u64;

            if offset.saturating_sub(last_notified) >= 64 * 1024 || Some(offset) == total {
                last_notified = offset;
                self.emit_progress(video_id, offset, total);
            }

            // Short read without Content-Range total means we reached EOF
            if total.is_none() && (bytes.len() as u64) < DOWNLOAD_CHUNK_SIZE {
                break;
            }
        }

        if offset == 0 {
            return Err("Downloaded audio stream was empty".to_string());
        }
        if let Some(t) = total {
            if t > 0 && offset < t {
                return Err(format!("Incomplete download ({offset}/{t} bytes)"));
            }
        }

        file.flush().map_err(|e| format!("Flush error: {e}"))?;
        self.emit_progress(video_id, offset, Some(offset));
        Ok(offset)
    }

    fn emit_progress(&self, video_id: &str, downloaded: u64, total: Option<u64>) {
        let st = DownloadStatus::Downloading { downloaded, total };
        self.active_downloads
            .write()
            .insert(video_id.to_string(), st.clone());
        let _ = self.event_tx.send(OfflineEvent::Progress {
            video_id: video_id.to_string(),
            status: st,
        });
    }
}

fn parse_content_range_total(header: &str) -> Option<u64> {
    // Format: "bytes 0-524287/3849201"
    let slash = header.rfind('/')?;
    let total_str = header[slash + 1..].trim();
    if total_str == "*" {
        None
    } else {
        total_str.parse::<u64>().ok()
    }
}

fn resp_ok_bytes(resp: &reqwest::Response) -> bool {
    resp.status().is_success()
}

pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    let truncated: String = trimmed.chars().take(64).collect();
    if truncated.is_empty() {
        "track".to_string()
    } else {
        truncated
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_filename_strips_windows_forbidden_chars() {
        assert_eq!(sanitize_filename("Song: <A/B>?*\"|"), "Song_ _A_B_____");
        assert_eq!(sanitize_filename("..."), "track");
    }

    #[test]
    fn parse_content_range_total_extracts_size() {
        assert_eq!(parse_content_range_total("bytes 0-524287/3849201"), Some(3849201));
        assert_eq!(parse_content_range_total("bytes 0-100/*"), None);
        assert_eq!(parse_content_range_total("invalid"), None);
    }

    #[test]
    fn live_downloads_complete_track_and_decodes_cleanly() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let tmp = std::env::temp_dir().join(format!("ytm_rust_live_dl_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let mgr = OfflineManager::new(tmp.clone());
        let client = YtMusicClient::new();

        let track = Track {
            video_id: "dQw4w9WgXcQ".to_string(),
            title: "Never Gonna Give You Up".to_string(),
            artists: vec!["Rick Astley".to_string()],
            artist_browse_id: None,
            album: None,
            album_browse_id: None,
            duration_secs: Some(212),
            duration_text: Some("3:32".to_string()),
            thumbnail_url: None,
            is_explicit: false,
            is_liked: None,
            is_disliked: None,
            local_audio_path: None,
            local_thumb_path: None,
            file_size_bytes: None,
            audio_format: None,
        };

        let saved = rt
            .block_on(mgr.download_track_inner(&client, track, AudioQuality::High, true))
            .expect("Live chunked download should succeed without stream read errors");

        let audio_path = saved.local_audio_path.expect("local_audio_path set");
        let meta = fs::metadata(&audio_path).expect("downloaded file exists");
        assert!(meta.len() > 200_000, "downloaded audio too small: {} bytes", meta.len());

        // Verify Symphonia can open and decode packets from the downloaded file!
        let f = fs::File::open(&audio_path).unwrap();
        let mss = symphonia::core::io::MediaSourceStream::new(Box::new(f), Default::default());
        let mut hint = symphonia::core::formats::probe::Hint::new();
        if let Some(ext) = audio_path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let mut probed = symphonia::default::get_probe()
            .probe(&hint, mss, Default::default(), Default::default())
            .expect("Downloaded file should probe cleanly in Symphonia");
        let first_pkt = probed
            .next_packet()
            .expect("First audio packet readable")
            .expect("Audio stream has at least one packet");
        assert!(!first_pkt.data.is_empty());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn offline_playlists_persist_and_reconstruct_in_order() {
        let tmp = std::env::temp_dir().join(format!("ytm_rust_pl_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let f1 = tmp.join("t1.m4a");
        let f2 = tmp.join("t2.m4a");
        fs::write(&f1, b"audio1").unwrap();
        fs::write(&f2, b"audio2").unwrap();

        let mgr = OfflineManager::new(tmp.clone());
        let mk = |id: &str, title: &str, p: PathBuf| Track {
            video_id: id.to_string(),
            title: title.to_string(),
            artists: vec!["Artist".to_string()],
            artist_browse_id: None,
            album: None,
            album_browse_id: None,
            duration_secs: Some(120),
            duration_text: Some("2:00".to_string()),
            thumbnail_url: None,
            is_explicit: false,
            is_liked: None,
            is_disliked: None,
            local_audio_path: Some(p),
            local_thumb_path: None,
            file_size_bytes: Some(6),
            audio_format: Some("M4A".to_string()),
        };
        *mgr.tracks.write() = vec![mk("vid_b", "Second", f2), mk("vid_a", "First", f1)];
        *mgr.playlists.write() = vec![OfflinePlaylist {
            browse_id: "VLPL123".to_string(),
            title: "Let's Larp".to_string(),
            subtitle: "Playlist".to_string(),
            description: None,
            thumbnail_url: None,
            local_thumb_path: None,
            track_video_ids: vec!["vid_a".to_string(), "vid_b".to_string()],
        }];
        mgr.save_catalog().unwrap();

        let mgr2 = OfflineManager::new(tmp.clone());
        assert_eq!(mgr2.list_playlists().len(), 1);
        let detail = mgr2.get_offline_playlist_detail("VLPL123").unwrap();
        assert_eq!(detail.title, "Let's Larp");
        assert_eq!(detail.tracks.len(), 2);
        assert_eq!(detail.tracks[0].video_id, "vid_a");
        assert_eq!(detail.tracks[1].video_id, "vid_b");

        mgr2.delete_playlist("VLPL123");
        assert!(mgr2.list_playlists().is_empty());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn offline_manager_discovers_and_deletes_local_files() {
        let tmp = std::env::temp_dir().join(format!("ytm_rust_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let sample_file = tmp.join("My Offline Song.m4a");
        fs::write(&sample_file, b"dummy audio bytes").unwrap();

        let mgr = OfflineManager::new(tmp.clone());
        let tracks = mgr.list_tracks();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].title, "My Offline Song");
        assert_eq!(tracks[0].audio_format.as_deref(), Some("M4A"));

        let vid = tracks[0].video_id.clone();
        mgr.delete_track(&vid);
        assert!(mgr.list_tracks().is_empty());
        assert!(!sample_file.exists());
        let _ = fs::remove_dir_all(&tmp);
    }
}
