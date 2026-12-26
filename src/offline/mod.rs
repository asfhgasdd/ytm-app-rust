use crate::model::{AudioQuality, DownloadStatus, Track};
use crate::ytmusic::YtMusicClient;
use crossbeam_channel::{unbounded, Receiver, Sender};
use futures_util::StreamExt;
use parking_lot::RwLock;
use reqwest::header::USER_AGENT;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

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
}

/// Manages offline downloaded songs, cover art caching, and local catalog persistence.
#[derive(Clone)]
pub struct OfflineManager {
    download_dir: Arc<RwLock<PathBuf>>,
    tracks: Arc<RwLock<Vec<Track>>>,
    active_downloads: Arc<RwLock<HashMap<String, DownloadStatus>>>,
    event_tx: Sender<OfflineEvent>,
    event_rx: Receiver<OfflineEvent>,
}

impl OfflineManager {
    pub fn new(download_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&download_dir);
        let (event_tx, event_rx) = unbounded();
        let mgr = Self {
            download_dir: Arc::new(RwLock::new(download_dir)),
            tracks: Arc::new(RwLock::new(Vec::new())),
            active_downloads: Arc::new(RwLock::new(HashMap::new())),
            event_tx,
            event_rx,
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

        let mut loaded = fs::read_to_string(self.catalog_path())
            .ok()
            .and_then(|s| serde_json::from_str::<OfflineCatalog>(&s).ok())
            .map(|c| c.tracks)
            .unwrap_or_default();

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
                        album: Some("Local Downloads".to_string()),
                        album_browse_id: None,
                        duration_secs: None,
                        duration_text: None,
                        thumbnail_url: None,
                        is_explicit: false,
                        is_liked: None,
                        local_audio_path: Some(path),
                        local_thumb_path: None,
                        file_size_bytes: size,
                        audio_format: Some(ext.to_ascii_uppercase()),
                    });
                }
            }
        }

        *self.tracks.write() = loaded;
        let _ = self.save_catalog();
    }

    fn save_catalog(&self) -> Result<(), String> {
        let catalog = OfflineCatalog {
            tracks: self.tracks.read().clone(),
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
        let stream = client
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
        let final_path = dir.join(format!("{base_name}.{}", stream.extension));
        let part_path = dir.join(format!("{base_name}.{}.part", stream.extension));

        // Download audio stream in chunks (supports large files with tiny RAM!)
        let resp = client
            .http_client()
            .get(&stream.url)
            .header(USER_AGENT, &stream.user_agent)
            .send()
            .await
            .map_err(|e| format!("Download request failed: {e}"))?;

        if !resp.status().is_success() {
            return Err(format!("Download HTTP error {}", resp.status()));
        }

        let total = resp.content_length().or(stream.content_length);
        let mut file =
            fs::File::create(&part_path).map_err(|e| format!("Create download file failed: {e}"))?;

        let mut downloaded: u64 = 0;
        let mut last_notified: u64 = 0;
        let mut byte_stream = resp.bytes_stream();

        while let Some(chunk_res) = byte_stream.next().await {
            let chunk = chunk_res.map_err(|e| format!("Stream read error: {e}"))?;
            file.write_all(&chunk)
                .map_err(|e| format!("Disk write error: {e}"))?;
            downloaded += chunk.len() as u64;

            if downloaded.saturating_sub(last_notified) >= 64 * 1024 || Some(downloaded) == total {
                last_notified = downloaded;
                let st = DownloadStatus::Downloading { downloaded, total };
                self.active_downloads
                    .write()
                    .insert(track.video_id.clone(), st.clone());
                let _ = self.event_tx.send(OfflineEvent::Progress {
                    video_id: track.video_id.clone(),
                    status: st,
                });
            }
        }
        file.flush().map_err(|e| format!("Flush error: {e}"))?;
        drop(file);

        fs::rename(&part_path, &final_path)
            .map_err(|e| format!("Failed finalizing downloaded file: {e}"))?;

        // Also download cover thumbnail locally so Offline Mode shows crisp album art
        let mut local_thumb_path = None;
        if let Some(ref thumb_url) = track.thumbnail_url {
            if let Ok(tresp) = client.http_client().get(thumb_url).send().await {
                if resp_ok_bytes(&tresp) {
                    if let Ok(bytes) = tresp.bytes().await {
                        let tp = self.covers_dir().join(format!("{}.img", sanitize_filename(&track.video_id)));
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
