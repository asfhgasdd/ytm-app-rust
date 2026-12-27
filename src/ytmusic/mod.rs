pub mod auth;
pub mod browser_login;
pub mod parser;

use crate::model::{
    AccountInfo, ArtistDetail, AudioQuality, HomePage, LibraryData, PlaylistDetail, ResolvedStream,
    ResolvedVideoStream, SearchFilter, SearchResults, Shelf, Track, TrackLyrics, TrackRelated,
};
use auth::{AuthSession, YTM_ORIGIN};
use parking_lot::RwLock;
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE, COOKIE, ORIGIN, REFERER, USER_AGENT};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const WEB_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const DEFAULT_WEB_REMIX_VERSION: &str = "1.20261213.16.00";

const VISIONOS_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15";
const IOS_UA: &str = "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)";
const ANDROID_VR_UA: &str = "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip";

struct ClientState {
    visitor_data: String,
    client_version: String,
    auth: Option<AuthSession>,
}

/// Pure-Rust asynchronous YouTube Music Innertube API client.
#[derive(Clone)]
pub struct YtMusicClient {
    http: reqwest::Client,
    state: Arc<RwLock<ClientState>>,
}

impl YtMusicClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .gzip(true)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .pool_max_idle_per_host(4)
            .build()
            .expect("Failed creating reqwest client");

        Self {
            http,
            state: Arc::new(RwLock::new(ClientState {
                visitor_data: String::new(),
                client_version: DEFAULT_WEB_REMIX_VERSION.to_string(),
                auth: None,
            })),
        }
    }

    pub fn http_client(&self) -> &reqwest::Client {
        &self.http
    }

    pub fn set_auth(&self, auth: Option<AuthSession>) {
        self.state.write().auth = auth;
    }

    pub fn is_logged_in(&self) -> bool {
        self.state.read().auth.is_some()
    }

    /// Fetch fresh `visitorData` (preferring YouTube's reliable `/youtubei/v1/visitor_id`
    /// endpoint so consent redirects on the web page never leave `visitorData` empty) and
    /// `INNERTUBE_CLIENT_VERSION`.
    pub async fn ensure_bootstrapped(&self) {
        if !self.state.read().visitor_data.is_empty() {
            return;
        }

        // 1. Reliable API bootstrap via `/youtubei/v1/visitor_id`
        let vr_body = json!({
            "context": {
                "client": {
                    "clientName": "ANDROID_VR",
                    "clientVersion": "1.65.10",
                    "deviceMake": "Oculus",
                    "deviceModel": "Quest 3",
                    "osName": "Android",
                    "osVersion": "12L",
                    "androidSdkVersion": 32,
                    "hl": "en",
                    "gl": "US"
                }
            }
        });
        if let Ok(resp) = self
            .http
            .post("https://www.youtube.com/youtubei/v1/visitor_id?prettyPrint=false")
            .header(USER_AGENT, ANDROID_VR_UA)
            .header(CONTENT_TYPE, "application/json")
            .json(&vr_body)
            .send()
            .await
        {
            if let Ok(val) = resp.json::<Value>().await {
                if let Some(vd) = val
                    .pointer("/responseContext/visitorData")
                    .and_then(|v| v.as_str())
                {
                    if !vd.is_empty() {
                        self.state.write().visitor_data = vd.to_string();
                    }
                }
            }
        }

        // 2. Fallback / clientVersion refresh from music.youtube.com
        if let Ok(resp) = self
            .http
            .get("https://music.youtube.com/")
            .header(USER_AGENT, WEB_UA)
            .header("Accept-Language", "en-US,en;q=0.9")
            .send()
            .await
        {
            if let Ok(body) = resp.text().await {
                let vd = extract_quoted_field(&body, "\"VISITOR_DATA\":\"");
                let cv = extract_quoted_field(&body, "\"INNERTUBE_CLIENT_VERSION\":\"");
                let mut st = self.state.write();
                if st.visitor_data.is_empty() {
                    if let Some(v) = vd {
                        if !v.is_empty() {
                            st.visitor_data = v;
                        }
                    }
                }
                if let Some(c) = cv {
                    if !c.is_empty() {
                        st.client_version = c;
                    }
                }
            }
        }
    }

    fn web_remix_context(&self) -> Value {
        let st = self.state.read();
        let mut client = json!({
            "clientName": "WEB_REMIX",
            "clientVersion": st.client_version,
            "hl": "en",
            "gl": "US",
        });
        if !st.visitor_data.is_empty() {
            client["visitorData"] = Value::String(st.visitor_data.clone());
        }
        json!({ "client": client })
    }

    fn web_remix_headers(&self) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(WEB_UA));
        headers.insert(ORIGIN, HeaderValue::from_static(YTM_ORIGIN));
        headers.insert(REFERER, HeaderValue::from_static("https://music.youtube.com/"));
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert("X-YouTube-Client-Name", HeaderValue::from_static("67"));

        let st = self.state.read();
        if let Ok(v) = HeaderValue::from_str(&st.client_version) {
            headers.insert("X-YouTube-Client-Version", v);
        }
        if !st.visitor_data.is_empty() {
            if let Ok(v) = HeaderValue::from_str(&st.visitor_data) {
                headers.insert("X-Goog-Visitor-Id", v);
            }
        }
        if let Some(ref auth) = st.auth {
            if let Ok(c) = HeaderValue::from_str(&auth.cookie_header) {
                headers.insert(COOKIE, c);
            }
            if let Ok(a) = HeaderValue::from_str(&auth.authorization_header()) {
                headers.insert(AUTHORIZATION, a);
            }
            if let Ok(u) = HeaderValue::from_str(&auth.auth_user_index.to_string()) {
                headers.insert("X-Goog-AuthUser", u);
            }
            headers.insert("X-Origin", HeaderValue::from_static(YTM_ORIGIN));
        }
        headers
    }

    async fn post_web_remix(&self, endpoint: &str, mut body: Value) -> Result<Value, String> {
        self.ensure_bootstrapped().await;
        body["context"] = self.web_remix_context();

        let url = format!("https://music.youtube.com/youtubei/v1/{endpoint}?prettyPrint=false");
        let resp = self
            .http
            .post(&url)
            .headers(self.web_remix_headers())
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Network error contacting YouTube Music: {e}"))?;

        let status = resp.status();
        // Persist rotated Google/YouTube session cookies (SIDCC, __Secure-1PSIDCC, __Secure-1PSIDTS, etc.)
        // back to DPAPI-encrypted storage so login stays fresh indefinitely!
        let set_cookies: Vec<String> = resp
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .map(|s| s.to_string())
            .collect();
        if !set_cookies.is_empty() {
            let updated_creds = {
                let mut st = self.state.write();
                if let Some(ref mut auth) = st.auth {
                    if auth.merge_set_cookies(&set_cookies) {
                        Some(crate::config::StoredCredentials {
                            cookie_header: auth.cookie_header.clone(),
                            auth_user_index: auth.auth_user_index,
                        })
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(creds) = updated_creds {
                let _ = crate::config::save_credentials(&creds);
            }
        }

        if !status.is_success() {
            let err_text = resp.text().await.unwrap_or_default();
            let snippet: String = err_text.chars().take(180).collect();
            return Err(format!("YouTube Music API HTTP {status}: {snippet}"));
        }

        resp.json::<Value>()
            .await
            .map_err(|e| format!("Failed parsing YouTube Music response: {e}"))
    }

    /// Load full Home page (real mood filter chips, backdrop banner, shelves, and continuation token).
    /// Pass `params = Some(chip.params)` to filter Home natively (e.g. Workout, Energize, Relax)
    /// exactly like `music.youtube.com` instead of running a text search!
    pub async fn get_home_page(&self, params: Option<&str>) -> Result<HomePage, String> {
        let mut payload = json!({ "browseId": "FEmusic_home" });
        if let Some(p) = params.filter(|p| !p.is_empty()) {
            payload["params"] = Value::String(p.to_string());
        }
        let json = self.post_web_remix("browse", payload).await?;
        let mut page = parser::parse_home_page(&json);
        if page.shelves.is_empty() && params.is_none() {
            if let Ok(explore) = self.get_explore().await {
                page.shelves = explore;
            }
        }
        Ok(page)
    }

    /// Fetch the next batch of Home shelves via YouTube Music's `sectionListRenderer` continuation token.
    pub async fn get_home_continuation(
        &self,
        continuation: &str,
    ) -> Result<(Vec<Shelf>, Option<String>), String> {
        let json = self
            .post_web_remix("browse", json!({ "continuation": continuation }))
            .await?;
        Ok(parser::parse_home_continuation(&json))
    }

    /// Load Home shelves including continuations (used by tests).
    #[cfg(test)]
    pub async fn get_home(&self) -> Result<Vec<Shelf>, String> {
        let mut page = self.get_home_page(None).await?;
        let mut cont = page.continuation.take();
        for _ in 0..3 {
            let Some(tok) = cont.take() else {
                break;
            };
            if let Ok((more, next_tok)) = self.get_home_continuation(&tok).await {
                page.shelves.extend(more);
                cont = next_tok;
            } else {
                break;
            }
        }
        Ok(page.shelves)
    }

    /// Load Explore / Charts / Moods & genres shelves (including continuation pages).
    pub async fn get_explore(&self) -> Result<Vec<Shelf>, String> {
        self.get_browse_shelves("FEmusic_explore", None).await
    }

    /// Load any shelf-based browse page (`FEmusic_explore`, `FEmusic_new_releases`,
    /// `FEmusic_charts`, `FEmusic_moods_and_genres`, or a specific Mood/Genre `browseId` + `params`).
    pub async fn get_browse_shelves(
        &self,
        browse_id: &str,
        params: Option<&str>,
    ) -> Result<Vec<Shelf>, String> {
        let mut payload = json!({ "browseId": browse_id });
        if let Some(p) = params.filter(|p| !p.is_empty()) {
            payload["params"] = Value::String(p.to_string());
        }
        let json = self.post_web_remix("browse", payload).await?;
        let mut page = parser::parse_home_page(&json);
        let mut cont = page.continuation.take();
        for _ in 0..3 {
            let Some(tok) = cont.take() else {
                break;
            };
            if let Ok((more, next_tok)) = self.get_home_continuation(&tok).await {
                page.shelves.extend(more);
                cont = next_tok;
            } else {
                break;
            }
        }
        Ok(page.shelves)
    }

    /// Search YouTube Music for songs, videos, albums, playlists.
    pub async fn search(&self, query: &str, filter: SearchFilter) -> Result<SearchResults, String> {
        let mut payload = json!({ "query": query });
        if let Some(params) = filter.innertube_params() {
            payload["params"] = Value::String(params.to_string());
        }
        let json = self.post_web_remix("search", payload).await?;
        Ok(parser::parse_search_results(&json, query))
    }

    /// Fetch instant search-as-you-type autocomplete queries & rich song/album matches.
    pub async fn get_search_suggestions(
        &self,
        input: &str,
    ) -> Result<crate::model::SearchSuggestions, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Ok(crate::model::SearchSuggestions::default());
        }
        let json = self
            .post_web_remix("music/get_search_suggestions", json!({ "input": trimmed }))
            .await?;
        Ok(parser::parse_search_suggestions(&json, trimmed))
    }

    /// Load ALL tracks for an Album (`MPREb_...`) or Playlist (`VL...` / `PL...` / `LM`),
    /// automatically following YouTube Music continuation tokens for playlists with >100 tracks!
    pub async fn get_playlist(&self, browse_id: &str) -> Result<PlaylistDetail, String> {
        let normalized_id = if browse_id.starts_with("PL")
            || browse_id.starts_with("RD")
            || browse_id.starts_with("OLAK")
            || browse_id == "LM"
        {
            format!("VL{browse_id}")
        } else {
            browse_id.to_string()
        };
        let json = self
            .post_web_remix("browse", json!({ "browseId": normalized_id }))
            .await?;
        let (mut detail, mut continuation) =
            parser::parse_playlist_detail_with_continuation(&json, &normalized_id);

        let is_album = normalized_id.starts_with("MPREb_");
        let fallback_album = if is_album {
            Some(detail.title.clone())
        } else {
            None
        };
        let fallback_thumb = detail.thumbnail_url.clone();

        // Paginate up to 30 continuation pages (~3,000 tracks) safely
        let mut seen_tokens = std::collections::HashSet::new();
        for _ in 0..30 {
            let Some(token) = continuation.take() else {
                break;
            };
            if !seen_tokens.insert(token.clone()) {
                break;
            }
            let Ok(page_json) = self
                .post_web_remix("browse", json!({ "continuation": token }))
                .await
            else {
                break;
            };
            let (more_tracks, next_tok) = parser::parse_playlist_continuation(
                &page_json,
                fallback_album.as_deref(),
                fallback_thumb.as_deref(),
            );
            if more_tracks.is_empty() {
                break;
            }
            detail.tracks.extend(more_tracks);
            continuation = next_tok;
        }

        Ok(detail)
    }

    /// Fetch Up Next / Auto-Radio queue starting from a track.
    pub async fn get_radio_queue(&self, video_id: &str) -> Result<Vec<Track>, String> {
        let json = self
            .post_web_remix(
                "next",
                json!({
                    "videoId": video_id,
                    "playlistId": format!("RDAMVM{video_id}"),
                    "isAudioOnly": true,
                }),
            )
            .await?;
        Ok(parser::parse_next_queue(&json))
    }

    /// Fetch official YouTube Music lyrics for a track (same `next` -> `MPLYt_...` -> `browse`
    /// flow used by desktop `music.youtube.com`). Returns `Ok(None)` if the song has no lyrics.
    pub async fn get_lyrics(&self, video_id: &str) -> Result<Option<TrackLyrics>, String> {
        if video_id.is_empty() || video_id.starts_with("local_") {
            return Ok(None);
        }
        let next_json = self
            .post_web_remix(
                "next",
                json!({
                    "videoId": video_id,
                    "isAudioOnly": true,
                    "enablePersistentPlaylistPanel": true,
                    "tunerSettingValue": "AUTOMIX_SETTING_NORMAL",
                }),
            )
            .await?;

        let Some(browse_id) = parser::parse_lyrics_browse_id(&next_json) else {
            return Ok(None);
        };

        let browse_json = self
            .post_web_remix("browse", json!({ "browseId": browse_id }))
            .await?;

        Ok(parser::parse_lyrics_response(video_id, &browse_json))
    }

    /// Fetch official YouTube Music `RELATED` tab for a track (`next` -> `MPTRt_...` -> `browse`).
    pub async fn get_related(&self, video_id: &str) -> Result<Option<TrackRelated>, String> {
        if video_id.is_empty() || video_id.starts_with("local_") {
            return Ok(None);
        }
        let next_json = self
            .post_web_remix(
                "next",
                json!({
                    "videoId": video_id,
                    "isAudioOnly": true,
                    "enablePersistentPlaylistPanel": true,
                }),
            )
            .await?;

        let Some(browse_id) = parser::parse_related_browse_id(&next_json) else {
            return Ok(None);
        };

        let browse_json = self
            .post_web_remix("browse", json!({ "browseId": browse_id }))
            .await?;

        Ok(parser::parse_related_response(video_id, &browse_json))
    }

    /// Load a full Artist / Profile channel page (`UC...` / `MPLA...`).
    pub async fn get_artist(&self, browse_id: &str) -> Result<ArtistDetail, String> {
        let json = self
            .post_web_remix("browse", json!({ "browseId": browse_id }))
            .await?;
        Ok(parser::parse_artist_detail(&json, browse_id))
    }

    /// Verify credentials and return active YouTube Music account profile.
    pub async fn verify_account(&self) -> Result<AccountInfo, String> {
        let auth_user = self
            .state
            .read()
            .auth
            .as_ref()
            .map(|a| a.auth_user_index)
            .ok_or_else(|| "Not signed in".to_string())?;

        let json = self
            .post_web_remix("account/account_menu", json!({}))
            .await?;

        parser::parse_account_info(&json, auth_user).ok_or_else(|| {
            "Cookies were accepted, but no signed-in Google account was returned. Please re-copy cookies while signed in to music.youtube.com."
                .to_string()
        })
    }

    /// Fetch authenticated Library (Combined Landing grid, Liked Songs, Playlists, Albums, Artists, History).
    /// Explicitly verifies session validity if results come back empty so expired cookies
    /// surface cleanly instead of leaving a blank black screen.
    pub async fn get_library(&self) -> Result<LibraryData, String> {
        if !self.is_logged_in() {
            return Err("Sign in to access your YouTube Music library.".into());
        }

        let (landing_res, liked_res, playlists_res, albums_res, artists_res, history_res) = tokio::join!(
            self.post_web_remix("browse", json!({ "browseId": "FEmusic_library_landing" })),
            self.get_playlist("VLLM"),
            self.post_web_remix("browse", json!({ "browseId": "FEmusic_liked_playlists" })),
            self.post_web_remix("browse", json!({ "browseId": "FEmusic_liked_albums" })),
            self.post_web_remix("browse", json!({ "browseId": "FEmusic_library_corpus_track_artists" })),
            self.post_web_remix("browse", json!({ "browseId": "FEmusic_history" })),
        );

        let landing_items = landing_res
            .as_ref()
            .ok()
            .map(|v| parser::parse_library_playlists(v))
            .unwrap_or_default();
        let liked_tracks = liked_res.map(|p| p.tracks).unwrap_or_default();
        let playlists = playlists_res
            .as_ref()
            .ok()
            .map(|v| parser::parse_library_playlists(v))
            .unwrap_or_default();
        let albums = albums_res
            .as_ref()
            .ok()
            .map(|v| parser::parse_library_playlists(v))
            .unwrap_or_default();
        let artists = artists_res
            .as_ref()
            .ok()
            .map(|v| parser::parse_library_playlists(v))
            .unwrap_or_default();
        let history_tracks = history_res
            .as_ref()
            .ok()
            .map(|v| parser::parse_history_tracks(v))
            .unwrap_or_default();

        if landing_items.is_empty()
            && playlists.is_empty()
            && liked_tracks.is_empty()
            && history_tracks.is_empty()
        {
            if self.verify_account().await.is_err() {
                return Err("SESSION_EXPIRED".into());
            }
        }

        Ok(LibraryData {
            landing_items,
            liked_tracks,
            playlists,
            albums,
            artists,
            history_tracks,
        })
    }

    /// Like or remove like on a track (requires login).
    pub async fn set_like_status(&self, video_id: &str, liked: bool) -> Result<(), String> {
        if !self.is_logged_in() {
            return Err("Sign in to like tracks.".into());
        }
        let endpoint = if liked { "like/like" } else { "like/removelike" };
        self.post_web_remix(
            endpoint,
            json!({
                "target": {
                    "videoId": video_id
                }
            }),
        )
        .await?;
        Ok(())
    }

    /// Dislike or remove dislike on a track (requires login).
    pub async fn set_dislike_status(&self, video_id: &str, disliked: bool) -> Result<(), String> {
        if !self.is_logged_in() {
            return Err("Sign in to dislike tracks.".into());
        }
        let endpoint = if disliked {
            "like/dislike"
        } else {
            "like/removelike"
        };
        self.post_web_remix(
            endpoint,
            json!({
                "target": {
                    "videoId": video_id
                }
            }),
        )
        .await?;
        Ok(())
    }

    /// Create a new YouTube Music playlist (`playlist/create`) and return its `playlistId`.
    pub async fn create_playlist(
        &self,
        title: &str,
        description: &str,
        privacy: &str,
    ) -> Result<String, String> {
        if !self.is_logged_in() {
            return Err("Sign in to create playlists.".into());
        }
        let priv_upper = match privacy.to_ascii_uppercase().as_str() {
            "PUBLIC" => "PUBLIC",
            "PRIVATE" => "PRIVATE",
            _ => "UNLISTED",
        };
        let resp = self
            .post_web_remix(
                "playlist/create",
                json!({
                    "title": title.trim(),
                    "description": description.trim(),
                    "privacyStatus": priv_upper,
                }),
            )
            .await?;
        let pid = resp
            .get("playlistId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        Ok(pid)
    }

    /// Add one or more tracks (`videoIds`) to a user playlist via `browse/edit_playlist`.
    pub async fn add_tracks_to_playlist(
        &self,
        browse_id: &str,
        video_ids: &[String],
    ) -> Result<(), String> {
        if !self.is_logged_in() {
            return Err("Sign in to save tracks to playlists.".into());
        }
        let playlist_id = browse_id.strip_prefix("VL").unwrap_or(browse_id);
        let actions: Vec<Value> = video_ids
            .iter()
            .filter(|v| !v.is_empty() && !v.starts_with("local_"))
            .map(|vid| {
                json!({
                    "action": "ACTION_ADD_VIDEO",
                    "addedVideoId": vid,
                })
            })
            .collect();
        if actions.is_empty() {
            return Err("No online tracks to add.".into());
        }
        self.post_web_remix(
            "browse/edit_playlist",
            json!({
                "playlistId": playlist_id,
                "actions": actions,
            }),
        )
        .await?;
        Ok(())
    }

    /// Subscribe or unsubscribe to an artist channel (`subscription/subscribe` / `unsubscribe`).
    pub async fn set_artist_subscribed(
        &self,
        channel_id: &str,
        subscribe: bool,
    ) -> Result<(), String> {
        if !self.is_logged_in() {
            return Err("Sign in to subscribe to artists.".into());
        }
        let endpoint = if subscribe {
            "subscription/subscribe"
        } else {
            "subscription/unsubscribe"
        };
        self.post_web_remix(
            endpoint,
            json!({
                "channelIds": [channel_id]
            }),
        )
        .await?;
        Ok(())
    }

    /// Fetch a YouTube Music auto-radio mix seeded from a playlist (`RDAMPL...`).
    pub async fn get_playlist_radio(&self, browse_id: &str) -> Result<Vec<Track>, String> {
        let raw_id = browse_id.strip_prefix("VL").unwrap_or(browse_id);
        let json = self
            .post_web_remix(
                "next",
                json!({
                    "playlistId": format!("RDAMPL{raw_id}"),
                    "isAudioOnly": true,
                }),
            )
            .await?;
        Ok(parser::parse_next_queue(&json))
    }

    /// Edit a user playlist's title, description, and privacy via Innertube `browse/edit_playlist`.
    pub async fn edit_playlist(
        &self,
        browse_id: &str,
        title: &str,
        description: &str,
        privacy: &str,
    ) -> Result<(), String> {
        if !self.is_logged_in() {
            return Err("Sign in to edit playlists.".into());
        }
        let playlist_id = browse_id.strip_prefix("VL").unwrap_or(browse_id);
        let mut actions = vec![
            json!({
                "action": "ACTION_SET_PLAYLIST_NAME",
                "playlistName": title.trim(),
            }),
            json!({
                "action": "ACTION_SET_PLAYLIST_DESCRIPTION",
                "playlistDescription": description.trim(),
            }),
        ];
        let priv_upper = privacy.to_ascii_uppercase();
        if matches!(priv_upper.as_str(), "PUBLIC" | "UNLISTED" | "PRIVATE") {
            actions.push(json!({
                "action": "ACTION_SET_PLAYLIST_PRIVACY",
                "playlistPrivacy": priv_upper,
            }));
        }
        self.post_web_remix(
            "browse/edit_playlist",
            json!({
                "playlistId": playlist_id,
                "actions": actions,
            }),
        )
        .await?;
        Ok(())
    }

    /// Delete a user playlist via Innertube `playlist/delete`.
    pub async fn delete_playlist(&self, browse_id: &str) -> Result<(), String> {
        if !self.is_logged_in() {
            return Err("Sign in to delete playlists.".into());
        }
        let playlist_id = browse_id.strip_prefix("VL").unwrap_or(browse_id);
        self.post_web_remix(
            "playlist/delete",
            json!({ "playlistId": playlist_id }),
        )
        .await?;
        Ok(())
    }

    /// Force-refresh `visitorData` from `/youtubei/v1/visitor_id` (recovers stale GVS sessions).
    pub async fn refresh_visitor_data(&self) -> String {
        if let Ok(resp) = self
            .http
            .post("https://www.youtube.com/youtubei/v1/visitor_id?prettyPrint=false")
            .header(USER_AGENT, WEB_UA)
            .header(CONTENT_TYPE, "application/json")
            .json(&json!({
                "context": {
                    "client": {
                        "clientName": "WEB_REMIX",
                        "clientVersion": self.state.read().client_version.clone(),
                        "hl": "en",
                        "gl": "US"
                    }
                }
            }))
            .send()
            .await
        {
            if let Ok(val) = resp.json::<Value>().await {
                if let Some(vd) = val
                    .pointer("/responseContext/visitorData")
                    .and_then(|v| v.as_str())
                {
                    if !vd.is_empty() {
                        self.state.write().visitor_data = vd.to_string();
                        return vd.to_string();
                    }
                }
            }
        }
        self.state.read().visitor_data.clone()
    }

    /// Fast 64-byte Range probe confirming a resolved `googlevideo.com` URL actually serves audio
    /// (prevents handing a `403 Forbidden` or dead CDN URL to the audio decoder!).
    async fn probe_stream_reachable(&self, stream: &ResolvedStream) -> bool {
        match self
            .http
            .get(&stream.url)
            .header(USER_AGENT, &stream.user_agent)
            .header(reqwest::header::RANGE, "bytes=0-63")
            .timeout(Duration::from_secs(6))
            .send()
            .await
        {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        }
    }

    /// Resolve a verified playable/downloadable full-song audio stream URL using multi-client
    /// fallback (`VISIONOS` -> fresh visitorData `VISIONOS` -> `ANDROID_VR` -> `IOS`),
    /// probing reachability so dead/403 CDN URLs transparently fall back before playback starts.
    pub async fn resolve_audio_stream(
        &self,
        video_id: &str,
        quality: AudioQuality,
        prefer_m4a: bool,
    ) -> Result<ResolvedStream, String> {
        self.ensure_bootstrapped().await;
        let visitor_data = self.state.read().visitor_data.clone();
        let mut errors = Vec::new();

        // Client 1 (Primary): VISIONOS 0.1 — verified 100% full-track download for M4A & WebM/Opus
        match self
            .resolve_with_visionos(video_id, &visitor_data, quality, prefer_m4a)
            .await
        {
            Ok(stream) if self.probe_stream_reachable(&stream).await => return Ok(stream),
            Ok(_) => {
                log::warn!("VISIONOS returned unreachable/403 URL for {video_id}, refreshing visitorData");
                let fresh_vd = self.refresh_visitor_data().await;
                for try_m4a in [prefer_m4a, !prefer_m4a] {
                    if let Ok(stream2) = self
                        .resolve_with_visionos(video_id, &fresh_vd, quality, try_m4a)
                        .await
                    {
                        if self.probe_stream_reachable(&stream2).await {
                            return Ok(stream2);
                        }
                    }
                }
                errors.push("VISIONOS: stream URL returned 403/unreachable".to_string());
            }
            Err(e) => {
                log::warn!("VISIONOS player resolution failed for {video_id}: {e}");
                errors.push(format!("VISIONOS: {e}"));
            }
        }

        let latest_vd = self.state.read().visitor_data.clone();

        // Client 2 (Fallback): ANDROID_VR 1.65.10
        match self
            .resolve_with_android_vr(video_id, &latest_vd, quality, prefer_m4a)
            .await
        {
            Ok(stream) if self.probe_stream_reachable(&stream).await => return Ok(stream),
            Ok(_) => {
                errors.push("ANDROID_VR: stream URL returned 403/unreachable".to_string());
            }
            Err(e) => {
                log::warn!("ANDROID_VR player resolution failed for {video_id}: {e}");
                errors.push(format!("ANDROID_VR: {e}"));
            }
        }

        // Client 3 (Fallback): IOS 20.10.4
        match self
            .resolve_with_ios(video_id, &latest_vd, quality, prefer_m4a)
            .await
        {
            Ok(stream) if self.probe_stream_reachable(&stream).await => return Ok(stream),
            Ok(_) => {
                errors.push("IOS: stream URL returned 403/unreachable".to_string());
                Err(format!("Could not resolve audio stream ({})", errors.join("; ")))
            }
            Err(e) => {
                log::warn!("IOS player resolution failed for {video_id}: {e}");
                errors.push(format!("IOS: {e}"));
                Err(format!("Could not resolve audio stream ({})", errors.join("; ")))
            }
        }
    }

    /// Resolve all playable direct video streams up to 4K (2160p60) across AV1, VP9, and H.264.
    /// Prefers `ANDROID_VR` first (exposes 4K 2160p + 1440p + 1080p60), then `VISIONOS`, then `IOS`.
    pub async fn resolve_video_stream(&self, video_id: &str) -> Result<crate::model::VideoStreamBundle, String> {
        self.ensure_bootstrapped().await;
        let visitor_data = self.state.read().visitor_data.clone();
        let clients: &[(&str, &str, &str)] = &[
            ("ANDROID_VR", "1.65.10", ANDROID_VR_UA),
            ("VISIONOS", "0.1", VISIONOS_UA),
            ("IOS", "20.10.4", IOS_UA),
        ];
        let mut last_err = "No video stream available".to_string();

        for &(cname, cver, ua) in clients {
            let mut client_obj = json!({
                "clientName": cname,
                "clientVersion": cver,
                "hl": "en",
                "gl": "US"
            });
            if !visitor_data.is_empty() {
                client_obj["visitorData"] = Value::String(visitor_data.clone());
            }
            let body = json!({
                "context": { "client": client_obj },
                "videoId": video_id,
                "contentCheckOk": true,
                "racyCheckOk": true
            });
            let mut req = self
                .http
                .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
                .header(USER_AGENT, ua)
                .header(CONTENT_TYPE, "application/json");
            if !visitor_data.is_empty() {
                req = req.header("X-Goog-Visitor-Id", &visitor_data);
            }
            let Ok(resp) = req.json(&body).send().await else {
                continue;
            };
            let Ok(val) = resp.json::<Value>().await else {
                continue;
            };
            match collect_video_formats(&val, ua) {
                Ok(bundle) => {
                    if let Some(first) = bundle.streams.first() {
                        let probe_ok = self
                            .http
                            .get(&first.url)
                            .header(USER_AGENT, &first.user_agent)
                            .header(reqwest::header::RANGE, "bytes=0-63")
                            .timeout(Duration::from_secs(6))
                            .send()
                            .await
                            .map(|r| r.status().is_success())
                            .unwrap_or(false);
                        if probe_ok {
                            return Ok(bundle);
                        }
                    }
                    last_err = format!("{cname}: video URL returned 403/unreachable");
                }
                Err(e) => last_err = format!("{cname}: {e}"),
            }
        }
        Err(last_err)
    }

    async fn resolve_with_visionos(
        &self,
        video_id: &str,
        visitor_data: &str,
        quality: AudioQuality,
        prefer_m4a: bool,
    ) -> Result<ResolvedStream, String> {
        let mut client = json!({
            "clientName": "VISIONOS",
            "clientVersion": "0.1",
            "deviceMake": "Apple",
            "deviceModel": "RealityDevice14,1",
            "osName": "visionOS",
            "osVersion": "1.3.21O771",
            "hl": "en",
            "gl": "US"
        });
        if !visitor_data.is_empty() {
            client["visitorData"] = Value::String(visitor_data.to_string());
        }
        let body = json!({
            "context": { "client": client },
            "videoId": video_id,
            "contentCheckOk": true,
            "racyCheckOk": true
        });

        let mut req = self
            .http
            .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .header(USER_AGENT, VISIONOS_UA)
            .header(CONTENT_TYPE, "application/json");
        if !visitor_data.is_empty() {
            req = req.header("X-Goog-Visitor-Id", visitor_data);
        }

        let resp = req
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("HTTP error: {e}"))?;
        let val: Value = resp
            .json()
            .await
            .map_err(|e| format!("JSON error: {e}"))?;
        pick_best_audio_format(&val, quality, prefer_m4a, VISIONOS_UA)
    }

    async fn resolve_with_ios(
        &self,
        video_id: &str,
        visitor_data: &str,
        quality: AudioQuality,
        prefer_m4a: bool,
    ) -> Result<ResolvedStream, String> {
        let body = json!({
            "context": {
                "client": {
                    "clientName": "IOS",
                    "clientVersion": "20.10.4",
                    "deviceMake": "Apple",
                    "deviceModel": "iPhone16,2",
                    "osName": "iPhone",
                    "osVersion": "18.3.2.22D82",
                    "visitorData": visitor_data,
                    "hl": "en",
                    "gl": "US"
                }
            },
            "videoId": video_id,
            "contentCheckOk": true,
            "racyCheckOk": true
        });

        let mut req = self
            .http
            .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .header(USER_AGENT, IOS_UA)
            .header(CONTENT_TYPE, "application/json");
        if !visitor_data.is_empty() {
            req = req.header("X-Goog-Visitor-Id", visitor_data);
        }

        let resp = req
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("IOS HTTP error: {e}"))?;
        let val: Value = resp
            .json()
            .await
            .map_err(|e| format!("IOS JSON error: {e}"))?;
        pick_best_audio_format(&val, quality, prefer_m4a, IOS_UA)
    }

    async fn resolve_with_android_vr(
        &self,
        video_id: &str,
        visitor_data: &str,
        quality: AudioQuality,
        prefer_m4a: bool,
    ) -> Result<ResolvedStream, String> {
        let body = json!({
            "context": {
                "client": {
                    "clientName": "ANDROID_VR",
                    "clientVersion": "1.65.10",
                    "deviceMake": "Oculus",
                    "deviceModel": "Quest 3",
                    "osName": "Android",
                    "osVersion": "12L",
                    "androidSdkVersion": 32,
                    "visitorData": visitor_data,
                    "hl": "en",
                    "gl": "US"
                }
            },
            "videoId": video_id,
            "contentCheckOk": true,
            "racyCheckOk": true
        });

        let mut req = self
            .http
            .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .header(USER_AGENT, ANDROID_VR_UA)
            .header(CONTENT_TYPE, "application/json");
        if !visitor_data.is_empty() {
            req = req.header("X-Goog-Visitor-Id", visitor_data);
        }

        let resp = req
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("ANDROID_VR HTTP error: {e}"))?;
        let val: Value = resp
            .json()
            .await
            .map_err(|e| format!("ANDROID_VR JSON error: {e}"))?;
        pick_best_audio_format(&val, quality, prefer_m4a, ANDROID_VR_UA)
    }
}

fn collect_video_formats(
    root: &Value,
    user_agent: &str,
) -> Result<crate::model::VideoStreamBundle, String> {
    use crate::model::{VideoCodec, VideoStreamBundle};

    let status = root
        .pointer("/playabilityStatus/status")
        .and_then(|v| v.as_str())
        .unwrap_or("UNKNOWN");
    if status != "OK" {
        return Err(format!("Playability {status}"));
    }

    let mut candidates: Vec<(i64, ResolvedVideoStream)> = Vec::new();
    for ptr in ["/streamingData/adaptiveFormats", "/streamingData/formats"] {
        let Some(arr) = root.pointer(ptr).and_then(|v| v.as_array()) else {
            continue;
        };
        for fmt in arr {
            let Some(mime) = fmt.get("mimeType").and_then(|v| v.as_str()) else {
                continue;
            };
            if !mime.starts_with("video/") {
                continue;
            }
            let codec = if mime.contains("avc1") && mime.starts_with("video/mp4") {
                VideoCodec::H264
            } else if mime.contains("av01") && mime.starts_with("video/mp4") {
                VideoCodec::Av1
            } else if (mime.contains("vp9") || mime.contains("vp09"))
                && mime.starts_with("video/webm")
            {
                VideoCodec::Vp9
            } else {
                continue;
            };
            let Some(url) = fmt.get("url").and_then(|v| v.as_str()) else {
                continue;
            };
            let width = fmt.get("width").and_then(|v| v.as_u64()).unwrap_or(640) as u32;
            let height = fmt.get("height").and_then(|v| v.as_u64()).unwrap_or(360) as u32;
            let fps = fmt.get("fps").and_then(|v| v.as_u64()).unwrap_or(30) as u32;
            let itag = fmt.get("itag").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let content_length = fmt
                .get("contentLength")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<u64>().ok());

            // Skip HDR/10-bit profiles only if SDR exists at same height by giving SDR a slight preference,
            // and rank strictly by resolution (2160p 4K > 1440p > 1080p > 720p > 480p > 360p),
            // then higher FPS (60fps > 30fps), then codec (MP4 H.264/AV1 > WebM VP9 for fastest MF seek/open).
            // Prefer H.264 / VP9 over AV1 (Windows MF opens VP9 4K & H.264 1080p immediately!)
            let codec_tiebreak: i64 = match codec {
                VideoCodec::H264 => 30,
                VideoCodec::Vp9 => 25,
                VideoCodec::Av1 => 15,
            };
            let hdr_penalty: i64 = if mime.contains("vp09.02") || mime.contains("av01.0.12M.10") {
                -5
            } else {
                0
            };
            let score: i64 = (height as i64) * 100 + (fps as i64) + codec_tiebreak + hdr_penalty;

            candidates.push((
                score,
                ResolvedVideoStream {
                    url: url.to_string(),
                    user_agent: user_agent.to_string(),
                    width,
                    height,
                    fps,
                    itag,
                    codec,
                    content_length,
                },
            ));
        }
    }

    candidates.sort_by_key(|(s, _)| -*s);
    let streams: Vec<ResolvedVideoStream> = candidates.into_iter().map(|(_, v)| v).collect();
    if streams.is_empty() {
        return Err("No playable video formats found".to_string());
    }
    Ok(VideoStreamBundle { streams })
}

fn pick_best_audio_format(
    root: &Value,
    quality: AudioQuality,
    prefer_m4a: bool,
    user_agent: &str,
) -> Result<ResolvedStream, String> {
    let status = root
        .pointer("/playabilityStatus/status")
        .and_then(|v| v.as_str())
        .unwrap_or("UNKNOWN");
    if status != "OK" {
        let reason = root
            .pointer("/playabilityStatus/reason")
            .and_then(|v| v.as_str())
            .unwrap_or("Track is not playable");
        return Err(format!("Playability {status}: {reason}"));
    }

    let loudness_db = root
        .pointer("/playerConfig/audioConfig/loudnessDb")
        .and_then(|v| v.as_f64())
        .map(|f| f as f32);

    let adaptive = root
        .pointer("/streamingData/adaptiveFormats")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "No adaptiveFormats returned by player".to_string())?;

    let mut candidates: Vec<ResolvedStream> = Vec::new();
    for fmt in adaptive {
        let Some(mime) = fmt.get("mimeType").and_then(|v| v.as_str()) else {
            continue;
        };
        if !mime.starts_with("audio/") {
            continue;
        }
        let Some(url) = fmt.get("url").and_then(|v| v.as_str()) else {
            continue;
        };
        let itag = fmt.get("itag").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let bitrate = fmt.get("bitrate").and_then(|v| v.as_u64()).unwrap_or(0);
        let content_length = fmt
            .get("contentLength")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<u64>().ok());
        let duration_ms = fmt
            .get("approxDurationMs")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<u64>().ok());
        let ext = if mime.contains("audio/mp4") {
            "m4a"
        } else if mime.contains("audio/webm") {
            "webm"
        } else {
            "audio"
        };

        // Note: itag 139 uses HE-AAC (mp4a.40.5) which some decoders handle differently;
        // symphonia handles AAC-LC (140: mp4a.40.2) and Opus (251/250/249) cleanly.
        candidates.push(ResolvedStream {
            url: url.to_string(),
            mime_type: mime.to_string(),
            itag,
            bitrate,
            content_length,
            duration_ms,
            loudness_db,
            user_agent: user_agent.to_string(),
            extension: ext.to_string(),
        });
    }

    if candidates.is_empty() {
        return Err("No direct audio stream URLs available in response".to_string());
    }

    // Score each candidate according to Symphonia decoder compatibility, quality & container preference
    candidates.sort_by_key(|c| {
        let is_m4a_lc = c.itag == 140 || c.mime_type.contains("mp4a.40.2");
        let is_he_aac = c.itag == 139 || c.mime_type.contains("mp4a.40.5");
        let is_opus = c.mime_type.contains("opus");
        let is_drc = c.url.contains("drc=1") || c.itag == 141;
        let codec_bonus: i64 = if is_he_aac {
            -500 // Avoid HE-AAC whenever AAC-LC or Opus exists
        } else if prefer_m4a {
            if is_m4a_lc {
                1000
            } else if is_opus {
                750
            } else {
                200
            }
        } else if is_opus {
            1000
        } else if is_m4a_lc {
            850
        } else {
            200
        };
        let drc_penalty: i64 = if is_drc { -120 } else { 0 };

        let bitrate_score: i64 = match quality {
            AudioQuality::High => (c.bitrate / 1000) as i64,
            AudioQuality::Medium => -((c.bitrate.abs_diff(128_000) / 1000) as i64),
            AudioQuality::Low => -((c.bitrate / 1000) as i64),
        };

        // Reverse sort (highest score first)
        -(codec_bonus + drc_penalty + bitrate_score)
    });

    Ok(candidates.remove(0))
}

fn extract_quoted_field(haystack: &str, prefix: &str) -> Option<String> {
    let start = haystack.find(prefix)? + prefix.len();
    let rest = &haystack[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_ytm_home_search_and_radio_parse_cleanly() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let client = YtMusicClient::new();

        let shelves = rt.block_on(client.get_home()).expect("get_home should succeed");
        assert!(!shelves.is_empty(), "expected non-empty Home shelves");

        let search = rt
            .block_on(client.search("daft punk instant crush", SearchFilter::Songs))
            .expect("search should succeed");
        assert!(!search.tracks.is_empty(), "expected song search results");
        assert!(!search.tracks[0].video_id.is_empty());

        let top_search = rt
            .block_on(client.search("cromatico (slowed)", SearchFilter::All))
            .expect("top search should succeed");
        assert!(
            top_search.tracks.len() >= 5,
            "expected >= 5 tracks for 'cromatico (slowed)', got {}",
            top_search.tracks.len()
        );

        let sugg = rt
            .block_on(client.get_search_suggestions("cromatico"))
            .expect("search suggestions should succeed");
        assert!(!sugg.queries.is_empty(), "expected autocomplete query suggestions");
        assert!(!sugg.items.is_empty(), "expected instant rich search items");

        let radio = rt
            .block_on(client.get_radio_queue(&search.tracks[0].video_id))
            .expect("radio queue should succeed");
        assert!(!radio.is_empty(), "expected non-empty radio queue");

        let lyrics = rt
            .block_on(client.get_lyrics(&search.tracks[0].video_id))
            .expect("get_lyrics should succeed");
        assert!(
            lyrics.is_some(),
            "expected official YouTube Music lyrics for Daft Punk - Instant Crush"
        );

        let related = rt
            .block_on(client.get_related(&search.tracks[0].video_id))
            .expect("get_related should succeed");
        assert!(
            related.as_ref().map(|r| !r.shelves.is_empty()).unwrap_or(false),
            "expected non-empty Related shelves for Daft Punk - Instant Crush"
        );

        let artist = rt
            .block_on(client.get_artist("UC_kRDKYrUlrbtrSiyu5Tflg"))
            .expect("get_artist should succeed for Daft Punk");
        assert!(
            !artist.top_songs.is_empty() && !artist.shelves.is_empty(),
            "expected Daft Punk top songs ({}) and shelves ({})",
            artist.top_songs.len(),
            artist.shelves.len()
        );
    }

    #[test]
    fn merges_rotated_set_cookies_and_ignores_deletions() {
        let mut sess = AuthSession::parse(
            "SAPISID=old_sap; SIDCC=old_cc; __Secure-1PSIDTS=old_ts",
            0,
        )
        .unwrap();
        let changed = sess.merge_set_cookies([
            "SIDCC=new_cc; Path=/; Secure",
            "__Secure-1PSIDTS=new_ts; Path=/; HttpOnly",
            "SAPISID=EXPIRED; expires=Thu, 01 Jan 1970 00:00:00 GMT",
        ]);
        assert!(changed);
        assert!(sess.cookie_header.contains("SIDCC=new_cc"));
        assert!(sess.cookie_header.contains("__Secure-1PSIDTS=new_ts"));
        assert_eq!(sess.sapisid, "old_sap");
    }
}
