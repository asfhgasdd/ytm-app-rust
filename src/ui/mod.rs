pub mod icons;
pub mod theme;
pub mod views;

use crate::audio::{AudioEngine, AudioEvent, AudioSourceSpec};
use crate::config::{
    clear_credentials, default_keybinds, load_credentials, save_credentials, AppSettings,
    KeybindAction, StoredCredentials,
};
use crate::discord_rpc::{DiscordRpcManager, PresenceUpdate};
use crate::hotkeys::{winit_key_to_combo, GlobalHotkeyManager};
use crate::images::ImageCache;
use crate::model::{
    format_duration, AccountInfo, ArtistDetail, HomePage, LibraryData, MoodChip, PlaylistDetail,
    RepeatMode, SearchFilter, SearchResults, Shelf, ShelfItemKind, Track, TrackLyrics,
    TrackRelated, VideoQuality, VideoStreamBundle,
};
use crate::offline::{OfflineEvent, OfflineManager};
use crate::popup::{PopupAction, PopupPayload, SongPopupManager};
use crate::render::software::SoftwareRasterizer;
use crate::tray::{TrayEvent, TrayManager};
use crate::video::VideoEngine;
use crate::ui::icons::{draw_ytm_logo, icon_button, paint_icon, Icon};
use crate::ui::theme::{
    accent_color, apply_accent_visuals, apply_hover_pointer_cursor, configure_egui, draw_thumb,
    paint_blurred_cover_backdrop, skeleton_circle, skeleton_rect, skeleton_shimmer_color,
    BG_CANVAS, BG_PLAYER, BG_SEARCH, BG_SIDEBAR, BG_SURFACE, BORDER_SUBTLE, GREEN_OFFLINE,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::views::{
    render_artist, render_downloads, render_explore, render_home, render_library,
    render_player_overlay, render_playlist, render_search, render_settings, sidebar_nav_item,
    sidebar_playlist_item, ytm_white_pill_btn, DownloadsSubTab, LibrarySort, LibrarySubTab,
    NavTab, PlayerOverlayTab, PlaylistSort, SettingsSubTab, UiIntent, ViewCtx,
};
use crate::ytmusic::auth::AuthSession;
use crate::ytmusic::browser_login::run_interactive_google_login;
use crate::ytmusic::YtMusicClient;
use crossbeam_channel::{unbounded, Receiver, Sender};
use egui::{pos2, vec2, Color32, CornerRadius, Frame, Margin, Rect, RichText, Sense, Stroke, Vec2};
use rand::seq::SliceRandom;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowAttributes, WindowId};

enum AsyncMsg {
    HomeLoaded {
        request_id: u64,
        result: Result<HomePage, String>,
    },
    HomeContinuationLoaded {
        request_id: u64,
        shelves: Vec<Shelf>,
        continuation: Option<String>,
        done: bool,
    },
    ExploreLoaded(Result<Vec<Shelf>, String>),
    SearchLoaded(Result<SearchResults, String>),
    SearchSuggestionsLoaded(crate::model::SearchSuggestions),
    LyricsLoaded {
        video_id: String,
        result: Result<Option<TrackLyrics>, String>,
    },
    RelatedLoaded {
        video_id: String,
        result: Result<Option<TrackRelated>, String>,
    },
    ArtistLoaded(Result<ArtistDetail, String>),
    PlaylistLoaded(Result<PlaylistDetail, String>),
    PlaylistCreated(Result<(String, String), String>),
    TracksAddedToPlaylist {
        playlist_title: String,
        count: usize,
        result: Result<(), String>,
    },
    ArtistSubscribed {
        channel_id: String,
        subscribed: bool,
        result: Result<(), String>,
    },
    DislikeResult(Result<(String, bool), String>),
    PlaylistMixLoaded(Result<Vec<Track>, String>),
    PlaylistEdited {
        browse_id: String,
        title: String,
        description: String,
        result: Result<(), String>,
    },
    PlaylistDeleted {
        browse_id: String,
        title: String,
        result: Result<(), String>,
    },
    LibraryLoaded(Result<LibraryData, String>),
    RadioLoaded {
        seed_video_id: String,
        tracks: Vec<Track>,
    },
    StreamResolved {
        request_id: u64,
        track: Track,
        resume_at_secs: Option<f64>,
        result: Result<crate::model::ResolvedStream, String>,
    },
    VideoStreamResolved {
        request_id: u64,
        video_id: String,
        result: Result<VideoStreamBundle, String>,
    },
    AuthVerified {
        cookie_header: String,
        auth_user: u8,
        result: Result<AccountInfo, String>,
    },
    LikeResult(Result<(String, bool), String>),
}

pub fn run_app(rt: tokio::runtime::Runtime) {
    let event_loop = EventLoop::new().expect("Failed creating winit event loop");
    let mut app = YtmApp::new(rt);
    let _ = event_loop.run_app(&mut app);
}

struct YtmApp {
    rt: tokio::runtime::Runtime,
    window: Option<Arc<Window>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    egui_ctx: egui::Context,
    egui_winit: Option<egui_winit::State>,
    rasterizer: SoftwareRasterizer,

    // Core subsystems
    settings: AppSettings,
    ytm: YtMusicClient,
    audio: AudioEngine,
    video: VideoEngine,
    offline: OfflineManager,
    images: ImageCache,
    popup: SongPopupManager,
    hotkeys: GlobalHotkeyManager,
    tray: TrayManager,
    discord: DiscordRpcManager,

    // Async background messaging
    async_tx: Sender<AsyncMsg>,
    async_rx: Receiver<AsyncMsg>,

    // Playback & queue state
    queue: Vec<Track>,
    queue_index: Option<usize>,
    current_track: Option<Track>,
    current_is_offline: bool,
    current_generation: u64,
    stream_request_counter: u64,
    stall_recoveries: u8,
    pending_seek_after_load: Option<(u64, f64)>,
    loading_track: bool,
    loading_started_at: Option<Instant>,
    status_toast: Option<(String, Instant)>,

    // Navigation & YTM desktop layout state
    active_tab: NavTab,
    sidebar_collapsed: bool,
    player_overlay_open: bool,
    player_overlay_tab: PlayerOverlayTab,
    lyrics_loading: bool,
    lyrics_cache: std::collections::HashMap<String, Option<TrackLyrics>>,
    related_loading: bool,
    related_cache: std::collections::HashMap<String, Option<TrackRelated>>,
    video_mode: bool,
    video_fullscreen: bool,
    video_fullscreen_was_maximized: bool,
    video_loading: bool,
    video_request_counter: u64,
    video_active_for_id: Option<String>,
    video_stream_bundle: Option<VideoStreamBundle>,
    video_quality_menu_open: bool,
    video_last_pointer_move: Instant,
    awaiting_video_first_frame: Option<Instant>,
    queue_source_label: String,
    artist_loading: bool,
    artist_detail: Option<ArtistDetail>,
    artist_bio_expanded: bool,
    account_menu_open: bool,
    track_menu: Option<(Track, egui::Pos2)>,
    save_to_playlist_tracks: Option<Vec<Track>>,
    create_playlist_open: bool,
    create_playlist_title: String,
    create_playlist_desc: String,
    create_playlist_privacy: String,
    focus_search_next: bool,
    library_subtab: LibrarySubTab,
    library_sort: LibrarySort,
    library_sort_menu_open: bool,
    settings_subtab: SettingsSubTab,
    home_loading: bool,
    home_loading_more: bool,
    home_request_id: u64,
    home_chips: Vec<MoodChip>,
    home_shelves: Vec<Shelf>,
    home_continuation: Option<String>,
    home_backdrop_url: Option<String>,
    home_error: Option<String>,
    active_mood: Option<String>,
    active_mood_params: Option<String>,
    explore_loading: bool,
    explore_shelves: Vec<Shelf>,
    explore_root_shelves: Vec<Shelf>,
    explore_category_title: Option<String>,
    search_input: String,
    search_filter: SearchFilter,
    search_loading: bool,
    search_results: Option<SearchResults>,
    search_dropdown_open: bool,
    search_suggestions: crate::model::SearchSuggestions,
    last_suggest_query: String,
    pending_suggest: Option<(String, Instant)>,
    search_suggest_loading: bool,
    library_loading: bool,
    library_data: LibraryData,
    playlist_loading: bool,
    playlist_detail: Option<PlaylistDetail>,
    playlist_sort: PlaylistSort,
    playlist_menu_open: bool,
    playlist_find_open: bool,
    playlist_find_query: String,
    playlist_edit_open: bool,
    playlist_edit_tab: u8,
    playlist_edit_title: String,
    playlist_edit_desc: String,
    playlist_edit_privacy: String,
    playlist_edit_voting: String,
    playlist_privacy_menu_open: bool,
    playlist_voting_menu_open: bool,
    playlist_collab_enabled: bool,
    playlist_collab_allow_new: bool,
    playlist_share_open: bool,
    playlist_confirm_delete: bool,
    pending_browse_autoplay: Option<(String, bool)>,
    session_expired: bool,
    download_dir_draft: String,
    download_filter: String,
    downloads_subtab: DownloadsSubTab,
    auth_busy: bool,
    login_cancel: Option<Arc<AtomicBool>>,
    auth_status_msg: Option<(bool, String)>,

    // Input, window, and CPU-saving scheduling state
    modifiers: ModifiersState,
    recording_keybind: Option<KeybindAction>,
    window_focused: bool,
    window_visible: bool,
    last_surface_size: (u32, u32),
    needs_repaint: bool,
    next_egui_repaint: Option<Instant>,
    last_render: Instant,
    last_interaction: Instant,
    display_frame_interval: Duration,
    pending_popup_art_for: Option<String>,
    seek_drag_value: Option<f64>,
    should_exit: bool,
}

impl YtmApp {
    fn new(rt: tokio::runtime::Runtime) -> Self {
        let mut settings = AppSettings::load();
        let ytm = YtMusicClient::new();

        if let Some(creds) = load_credentials() {
            if let Ok(session) = AuthSession::parse(&creds.cookie_header, creds.auth_user_index) {
                ytm.set_auth(Some(session));
            }
        } else {
            settings.account_info = None;
        }

        let handle = rt.handle().clone();
        let audio = AudioEngine::new(
            ytm.http_client().clone(),
            handle.clone(),
            settings.volume,
            settings.muted,
            settings.normalize_loudness,
        );
        let video = VideoEngine::new(ytm.http_client().clone(), handle.clone());
        let offline = OfflineManager::new(settings.download_dir.clone());
        let mut images = ImageCache::new(
            ytm.http_client().clone(),
            handle,
            settings.max_thumbnail_cache_mb,
        );
        images.set_offline_mode(settings.offline_mode);

        let popup = SongPopupManager::new();
        let mut hotkeys = GlobalHotkeyManager::new();
        hotkeys.apply(settings.global_keybinds_enabled, &settings.keybinds);
        let tray = TrayManager::new();
        let discord = DiscordRpcManager::new(
            settings.discord_rpc_enabled,
            settings.discord_rpc_client_id.clone(),
        );

        let egui_ctx = egui::Context::default();
        configure_egui(&egui_ctx, settings.accent);

        let (async_tx, async_rx) = unbounded();
        let download_dir_draft = settings.download_dir.to_string_lossy().to_string();
        let last_track = settings.last_track.clone();
        let initial_tab = if settings.offline_mode {
            NavTab::Downloads
        } else {
            NavTab::Home
        };

        let mut app = Self {
            rt,
            window: None,
            surface: None,
            egui_ctx,
            egui_winit: None,
            rasterizer: SoftwareRasterizer::new(),
            settings,
            ytm,
            audio,
            video,
            offline,
            images,
            popup,
            hotkeys,
            tray,
            discord,
            async_tx,
            async_rx,
            queue: last_track.iter().cloned().collect(),
            queue_index: last_track.as_ref().map(|_| 0),
            current_track: last_track,
            current_is_offline: false,
            current_generation: 0,
            stream_request_counter: 0,
            stall_recoveries: 0,
            pending_seek_after_load: None,
            loading_track: false,
            loading_started_at: None,
            status_toast: None,
            active_tab: initial_tab,
            sidebar_collapsed: false,
            player_overlay_open: false,
            player_overlay_tab: PlayerOverlayTab::UpNext,
            lyrics_loading: false,
            lyrics_cache: std::collections::HashMap::new(),
            related_loading: false,
            related_cache: std::collections::HashMap::new(),
            video_mode: false,
            video_fullscreen: false,
            video_fullscreen_was_maximized: false,
            video_loading: false,
            video_request_counter: 0,
            video_active_for_id: None,
            video_stream_bundle: None,
            video_quality_menu_open: false,
            video_last_pointer_move: Instant::now(),
            awaiting_video_first_frame: None,
            queue_source_label: "Queue".to_string(),
            artist_loading: false,
            artist_detail: None,
            artist_bio_expanded: false,
            account_menu_open: false,
            track_menu: None,
            save_to_playlist_tracks: None,
            create_playlist_open: false,
            create_playlist_title: String::new(),
            create_playlist_desc: String::new(),
            create_playlist_privacy: "Unlisted".to_string(),
            focus_search_next: false,
            library_subtab: LibrarySubTab::All,
            library_sort: LibrarySort::RecentlyPlayed,
            library_sort_menu_open: false,
            settings_subtab: SettingsSubTab::Account,
            home_loading: false,
            home_loading_more: false,
            home_request_id: 0,
            home_chips: Vec::new(),
            home_shelves: Vec::new(),
            home_continuation: None,
            home_backdrop_url: None,
            home_error: None,
            active_mood: None,
            active_mood_params: None,
            explore_loading: false,
            explore_shelves: Vec::new(),
            explore_root_shelves: Vec::new(),
            explore_category_title: None,
            search_input: String::new(),
            search_filter: SearchFilter::All,
            search_loading: false,
            search_results: None,
            search_dropdown_open: false,
            search_suggestions: crate::model::SearchSuggestions::default(),
            last_suggest_query: String::new(),
            pending_suggest: None,
            search_suggest_loading: false,
            library_loading: false,
            library_data: LibraryData::default(),
            playlist_loading: false,
            playlist_detail: None,
            playlist_sort: PlaylistSort::Default,
            playlist_menu_open: false,
            playlist_find_open: false,
            playlist_find_query: String::new(),
            playlist_edit_open: false,
            playlist_edit_tab: 0,
            playlist_edit_title: String::new(),
            playlist_edit_desc: String::new(),
            playlist_edit_privacy: "Unlisted".to_string(),
            playlist_edit_voting: "Voting off".to_string(),
            playlist_privacy_menu_open: false,
            playlist_voting_menu_open: false,
            playlist_collab_enabled: true,
            playlist_collab_allow_new: false,
            playlist_share_open: false,
            playlist_confirm_delete: false,
            pending_browse_autoplay: None,
            session_expired: false,
            download_dir_draft,
            download_filter: String::new(),
            downloads_subtab: DownloadsSubTab::All,
            auth_busy: false,
            login_cancel: None,
            auth_status_msg: None,
            modifiers: ModifiersState::empty(),
            recording_keybind: None,
            window_focused: true,
            window_visible: true,
            last_surface_size: (0, 0),
            needs_repaint: true,
            next_egui_repaint: None,
            last_render: Instant::now(),
            last_interaction: Instant::now(),
            display_frame_interval: Duration::from_micros(16_667),
            pending_popup_art_for: None,
            seek_drag_value: None,
            should_exit: false,
        };

        if !app.settings.offline_mode {
            app.trigger_load_home();
            if app.ytm.is_logged_in() {
                app.trigger_load_library();
            }
        }

        app
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), Instant::now()));
        self.needs_repaint = true;
    }

    fn save_settings(&self) {
        if let Err(e) = self.settings.save() {
            log::warn!("Failed saving settings: {e}");
        }
    }

    fn trigger_load_home(&mut self) {
        self.trigger_load_home_with_params(self.active_mood_params.clone());
    }

    fn trigger_load_home_with_params(&mut self, params: Option<String>) {
        if self.settings.offline_mode {
            return;
        }
        self.home_request_id += 1;
        let req_id = self.home_request_id;
        self.home_loading = true;
        self.home_loading_more = false;
        self.home_error = None;
        self.home_continuation = None;
        let ytm = self.ytm.clone();
        let tx = self.async_tx.clone();
        self.rt.spawn(async move {
            let res = ytm.get_home_page(params.as_deref()).await;
            let mut next_cont = res.as_ref().ok().and_then(|p| p.continuation.clone());
            let _ = tx.send(AsyncMsg::HomeLoaded {
                request_id: req_id,
                result: res,
            });

            // Automatically stream the next 5 continuation batches so Home has ALL ~12+ shelves
            // (Listen again, Song mixes, New releases, Forgotten favorites, Mixed for you,
            //  Long listens, Your daily discover, Trending community playlists, etc.)!
            let mut seen = std::collections::HashSet::new();
            for page_i in 0..5 {
                let Some(tok) = next_cont.take() else {
                    break;
                };
                if !seen.insert(tok.clone()) {
                    break;
                }
                match ytm.get_home_continuation(&tok).await {
                    Ok((more_shelves, following)) => {
                        let is_last = following.is_none() || page_i == 4;
                        next_cont = following.clone();
                        let _ = tx.send(AsyncMsg::HomeContinuationLoaded {
                            request_id: req_id,
                            shelves: more_shelves,
                            continuation: following,
                            done: is_last,
                        });
                    }
                    Err(_) => {
                        let _ = tx.send(AsyncMsg::HomeContinuationLoaded {
                            request_id: req_id,
                            shelves: Vec::new(),
                            continuation: None,
                            done: true,
                        });
                        break;
                    }
                }
            }
        });
        self.needs_repaint = true;
    }

    fn trigger_load_more_home(&mut self) {
        if self.settings.offline_mode || self.home_loading || self.home_loading_more {
            return;
        }
        let Some(tok) = self.home_continuation.take() else {
            return;
        };
        self.home_loading_more = true;
        let req_id = self.home_request_id;
        let ytm = self.ytm.clone();
        let tx = self.async_tx.clone();
        self.rt.spawn(async move {
            match ytm.get_home_continuation(&tok).await {
                Ok((more_shelves, following)) => {
                    let _ = tx.send(AsyncMsg::HomeContinuationLoaded {
                        request_id: req_id,
                        shelves: more_shelves,
                        continuation: following,
                        done: true,
                    });
                }
                Err(_) => {
                    let _ = tx.send(AsyncMsg::HomeContinuationLoaded {
                        request_id: req_id,
                        shelves: Vec::new(),
                        continuation: None,
                        done: true,
                    });
                }
            }
        });
        self.needs_repaint = true;
    }

    fn trigger_load_explore(&mut self) {
        if self.settings.offline_mode {
            return;
        }
        self.explore_category_title = None;
        self.explore_loading = true;
        let ytm = self.ytm.clone();
        let tx = self.async_tx.clone();
        self.rt.spawn(async move {
            let res = ytm.get_explore().await;
            let _ = tx.send(AsyncMsg::ExploreLoaded(res));
        });
        self.needs_repaint = true;
    }

    fn trigger_open_explore_category(
        &mut self,
        title: String,
        browse_id: String,
        params: Option<String>,
    ) {
        if self.settings.offline_mode {
            self.show_toast("Unavailable while offline");
            return;
        }
        if self.explore_category_title.is_none() && !self.explore_shelves.is_empty() {
            self.explore_root_shelves = self.explore_shelves.clone();
        }
        self.player_overlay_open = false;
        self.active_tab = NavTab::Explore;
        self.explore_category_title = Some(title);
        self.explore_shelves.clear();
        self.explore_loading = true;
        let ytm = self.ytm.clone();
        let tx = self.async_tx.clone();
        self.rt.spawn(async move {
            let res = ytm.get_browse_shelves(&browse_id, params.as_deref()).await;
            let _ = tx.send(AsyncMsg::ExploreLoaded(res));
        });
        self.needs_repaint = true;
    }

    fn trigger_search(&mut self, query: String, filter: SearchFilter) {
        if self.settings.offline_mode {
            self.show_toast("Offline mode is enabled");
            return;
        }
        self.player_overlay_open = false;
        self.active_tab = NavTab::Search;
        self.settings.push_recent_search(&query);
        self.save_settings();
        self.search_loading = true;
        let ytm = self.ytm.clone();
        let tx = self.async_tx.clone();
        self.rt.spawn(async move {
            let res = ytm.search(&query, filter).await;
            let _ = tx.send(AsyncMsg::SearchLoaded(res));
        });
        self.needs_repaint = true;
    }

    fn trigger_open_browse(&mut self, browse_id: String) {
        if self.settings.offline_mode {
            if let Some(offline_detail) = self.offline.get_offline_playlist_detail(&browse_id) {
                self.player_overlay_open = false;
                self.active_tab = NavTab::Playlist;
                self.playlist_loading = false;
                self.playlist_sort = PlaylistSort::Default;
                self.playlist_menu_open = false;
                self.playlist_find_open = false;
                self.playlist_find_query.clear();
                self.playlist_edit_open = false;
                self.playlist_share_open = false;
                self.playlist_confirm_delete = false;
                self.playlist_detail = Some(offline_detail);
                self.needs_repaint = true;
                return;
            }
            self.show_toast("Unavailable while offline");
            return;
        }
        if browse_id.starts_with("UC") || browse_id.starts_with("MPLA") {
            self.player_overlay_open = false;
            self.active_tab = NavTab::Artist;
            self.artist_loading = true;
            self.artist_bio_expanded = false;
            let ytm = self.ytm.clone();
            let tx = self.async_tx.clone();
            self.rt.spawn(async move {
                let res = ytm.get_artist(&browse_id).await;
                let _ = tx.send(AsyncMsg::ArtistLoaded(res));
            });
            self.needs_repaint = true;
            return;
        }
        self.player_overlay_open = false;
        self.active_tab = NavTab::Playlist;
        self.playlist_loading = true;
        let ytm = self.ytm.clone();
        let tx = self.async_tx.clone();
        self.rt.spawn(async move {
            let res = ytm.get_playlist(&browse_id).await;
            let _ = tx.send(AsyncMsg::PlaylistLoaded(res));
        });
        self.needs_repaint = true;
    }

    fn trigger_load_related_for_current(&mut self) {
        let Some(vid) = self.current_track.as_ref().map(|t| t.video_id.clone()) else {
            self.related_loading = false;
            return;
        };
        if self.related_cache.contains_key(&vid) || self.settings.offline_mode {
            self.related_loading = false;
            return;
        }
        self.related_loading = true;
        let ytm = self.ytm.clone();
        let tx = self.async_tx.clone();
        self.rt.spawn(async move {
            let result = ytm.get_related(&vid).await;
            let _ = tx.send(AsyncMsg::RelatedLoaded {
                video_id: vid,
                result,
            });
        });
        self.needs_repaint = true;
    }

    fn set_video_fullscreen(&mut self, enable: bool) {
        if self.video_fullscreen == enable {
            return;
        }
        self.video_fullscreen = enable;
        self.video_quality_menu_open = false;
        self.video_last_pointer_move = Instant::now();
        if let Some(ref win) = self.window {
            if enable {
                self.video_fullscreen_was_maximized = win.is_maximized();
                win.set_fullscreen(Some(Fullscreen::Borderless(None)));
                let mon_w = win
                    .current_monitor()
                    .map(|m| m.size().width)
                    .unwrap_or(3840);
                self.video.set_target_max_width(mon_w.max(1920));
            } else {
                win.set_fullscreen(None);
                if self.video_fullscreen_was_maximized {
                    win.set_maximized(true);
                }
                self.video.set_target_max_width(1280);
            }
        }
        self.needs_repaint = true;
    }

    fn restart_video_with_current_bundle(&mut self) {
        let Some(ref bundle) = self.video_stream_bundle else {
            return;
        };
        let candidates = bundle.ordered_candidates(self.settings.video_quality);
        if candidates.is_empty() {
            return;
        }
        let start_ms = (self.audio.position_secs().max(0.0) * 1000.0) as u64;
        self.video.sync_audio_clock(start_ms, self.audio.is_playing());
        let max_w = if self.video_fullscreen {
            self.window
                .as_ref()
                .and_then(|w| w.current_monitor())
                .map(|m| m.size().width)
                .unwrap_or(3840)
                .max(1920)
        } else {
            1280
        };
        self.video.set_target_max_width(max_w);
        self.video.start(candidates, start_ms);
        self.needs_repaint = true;
    }

    fn stop_video_playback(&mut self) {
        if self.video_fullscreen {
            self.set_video_fullscreen(false);
        }
        if self.awaiting_video_first_frame.take().is_some() {
            self.audio.play();
        }
        self.video_request_counter += 1;
        self.video_loading = false;
        self.video_active_for_id = None;
        self.video_stream_bundle = None;
        self.video_quality_menu_open = false;
        self.video.stop();
    }

    fn sync_video_playback_state(&mut self) {
        let should_run = self.player_overlay_open && self.video_mode && !self.settings.offline_mode;
        if !should_run {
            if self.video.is_active() || self.video_loading {
                self.stop_video_playback();
            }
            return;
        }
        let Some(vid) = self.current_track.as_ref().map(|t| t.video_id.clone()) else {
            self.stop_video_playback();
            return;
        };
        if vid.starts_with("local_") {
            self.stop_video_playback();
            return;
        }
        if self.video_active_for_id.as_deref() == Some(vid.as_str())
            && (self.video.is_active() || self.video_loading)
        {
            return;
        }
        self.video.stop();
        self.video_request_counter += 1;
        let req_id = self.video_request_counter;
        self.video_loading = true;
        self.video_active_for_id = Some(vid.clone());
        let ytm = self.ytm.clone();
        let tx = self.async_tx.clone();
        self.rt.spawn(async move {
            let result = ytm.resolve_video_stream(&vid).await;
            let _ = tx.send(AsyncMsg::VideoStreamResolved {
                request_id: req_id,
                video_id: vid,
                result,
            });
        });
        self.needs_repaint = true;
    }

    fn trigger_load_lyrics_for_current(&mut self) {
        let Some(vid) = self.current_track.as_ref().map(|t| t.video_id.clone()) else {
            self.lyrics_loading = false;
            return;
        };
        if self.lyrics_cache.contains_key(&vid) || self.settings.offline_mode {
            self.lyrics_loading = false;
            return;
        }
        self.lyrics_loading = true;
        let ytm = self.ytm.clone();
        let tx = self.async_tx.clone();
        self.rt.spawn(async move {
            let result = ytm.get_lyrics(&vid).await;
            let _ = tx.send(AsyncMsg::LyricsLoaded {
                video_id: vid,
                result,
            });
        });
        self.needs_repaint = true;
    }

    fn trigger_load_library(&mut self) {
        if self.settings.offline_mode || !self.ytm.is_logged_in() {
            return;
        }
        self.library_loading = true;
        let ytm = self.ytm.clone();
        let tx = self.async_tx.clone();
        self.rt.spawn(async move {
            let res = ytm.get_library().await;
            let _ = tx.send(AsyncMsg::LibraryLoaded(res));
        });
        self.needs_repaint = true;
    }

    fn play_single_track(&mut self, track: Track, start_radio: bool) {
        self.queue = vec![track.clone()];
        self.queue_index = Some(0);
        self.start_playback_for_track(track.clone(), true);

        if start_radio && self.settings.auto_radio && !self.settings.offline_mode {
            let seed = track.video_id.clone();
            let ytm = self.ytm.clone();
            let tx = self.async_tx.clone();
            self.rt.spawn(async move {
                if let Ok(tracks) = ytm.get_radio_queue(&seed).await {
                    let _ = tx.send(AsyncMsg::RadioLoaded {
                        seed_video_id: seed,
                        tracks,
                    });
                }
            });
        }
    }

    fn play_track_list(&mut self, mut tracks: Vec<Track>, start_index: usize, shuffle: bool) {
        if tracks.is_empty() {
            return;
        }
        let chosen = if shuffle {
            let mut rng = rand::thread_rng();
            tracks.shuffle(&mut rng);
            0
        } else {
            start_index.min(tracks.len() - 1)
        };
        let first = tracks[chosen].clone();
        self.queue = tracks;
        self.queue_index = Some(chosen);
        self.start_playback_for_track(first, true);
    }

    fn start_playback_for_track(&mut self, track: Track, trigger_popup: bool) {
        self.start_playback_for_track_at(track, trigger_popup, None);
    }

    fn start_playback_for_track_at(
        &mut self,
        mut track: Track,
        trigger_popup: bool,
        resume_at_secs: Option<f64>,
    ) {
        if let Some(offline_track) = self.offline.get_offline_track(&track.video_id) {
            track.local_audio_path = offline_track.local_audio_path;
            track.local_thumb_path = offline_track.local_thumb_path.or(track.local_thumb_path);
            track.audio_format = offline_track.audio_format.or(track.audio_format);
            track.file_size_bytes = offline_track.file_size_bytes.or(track.file_size_bytes);
        }

        let is_local = track.is_offline_available();
        if !is_local && self.settings.offline_mode {
            self.show_toast(format!("\"{}\" is not downloaded", track.title));
            return;
        }

        self.current_track = Some(track.clone());
        self.current_is_offline = is_local;
        self.stall_recoveries = 0;
        self.pending_seek_after_load = None;
        self.settings.last_track = Some(track.clone());
        self.save_settings();
        if self.player_overlay_open {
            self.trigger_load_lyrics_for_current();
            if self.player_overlay_tab == PlayerOverlayTab::Related {
                self.trigger_load_related_for_current();
            }
        }
        self.sync_video_playback_state();

        let _ = self.images.get_or_load(
            track.local_thumb_path.as_deref(),
            track.thumbnail_url.as_deref(),
        );

        if trigger_popup {
            self.fire_song_popup(&track, is_local, true);
        }

        if let Some(local_path) = track.local_audio_path.clone().filter(|p| p.exists()) {
            self.loading_track = false;
            self.loading_started_at = None;
            self.stream_request_counter += 1;
            let gen = self.audio.load_and_play(
                AudioSourceSpec::LocalFile {
                    path: local_path,
                    loudness_db: None,
                },
                true,
            );
            self.current_generation = gen;
            if let Some(sec) = resume_at_secs.filter(|&s| s > 0.5) {
                self.pending_seek_after_load = Some((gen, sec));
            }
        } else {
            self.loading_track = true;
            self.loading_started_at = Some(Instant::now());
            self.stream_request_counter += 1;
            let req_id = self.stream_request_counter;
            let ytm = self.ytm.clone();
            let quality = self.settings.audio_quality;
            let prefer_m4a = self.settings.prefer_m4a_downloads;
            let tx = self.async_tx.clone();
            let vid = track.video_id.clone();

            self.rt.spawn(async move {
                let res = ytm.resolve_audio_stream(&vid, quality, prefer_m4a).await;
                let _ = tx.send(AsyncMsg::StreamResolved {
                    request_id: req_id,
                    track,
                    resume_at_secs,
                    result: res,
                });
            });
        }

        self.needs_repaint = true;
    }

    /// Seek cleanly inside the active track, or transparently reload & start playing at
    /// `target_sec` if the track had already finished (EOF), stopped, or wasn't loaded yet!
    fn seek_or_restart_at(&mut self, target_sec: f64) {
        let clamped = target_sec.max(0.0);
        if self.audio.has_loaded_track() {
            self.audio.seek(clamped);
            self.sync_discord_presence();
        } else if let Some(track) = self.current_track.clone() {
            self.start_playback_for_track_at(track, false, Some(clamped));
        }
        self.needs_repaint = true;
    }

    fn fire_song_popup(&mut self, track: &Track, is_offline: bool, is_playing: bool) {
        if !self.settings.popup.enabled {
            return;
        }
        if self.settings.popup.only_when_unfocused && self.window_focused && self.window_visible {
            return;
        }

        let art = self.images.get_raw(
            track.local_thumb_path.as_deref(),
            track.thumbnail_url.as_deref(),
        );
        if art.is_none() {
            self.pending_popup_art_for = Some(track.video_id.clone());
        } else {
            self.pending_popup_art_for = None;
        }

        self.popup.show(PopupPayload {
            title: track.title.clone(),
            artist: track.artist_display(),
            album: track.album.clone(),
            is_offline,
            is_playing,
            accent_rgb: self.settings.accent.rgb(),
            art,
            settings: self.settings.popup.clone(),
        });
    }

    fn sync_discord_presence(&self) {
        if !self.settings.discord_rpc_enabled {
            return;
        }
        let dur = self.audio.duration_secs().max(
            self.current_track
                .as_ref()
                .and_then(|t| t.duration_secs)
                .unwrap_or(0) as f64,
        );
        self.discord.update(PresenceUpdate {
            track: self.current_track.clone(),
            is_playing: self.audio.is_playing(),
            position_secs: self.audio.position_secs(),
            duration_secs: dur,
            show_buttons: self.settings.discord_rpc_show_buttons,
        });
    }

    fn toggle_play_pause(&mut self) {
        if self.loading_track {
            if self
                .loading_started_at
                .map(|t| t.elapsed() >= Duration::from_secs(18))
                .unwrap_or(true)
            {
                self.loading_track = false;
                self.loading_started_at = None;
            }
        }
        if self.audio.is_playing() {
            self.audio.pause();
            self.popup.update_playing(false);
        } else if self.loading_track {
            return;
        } else if self.audio.has_loaded_track() {
            self.audio.play();
            self.popup.update_playing(true);
        } else if let Some(track) = self.current_track.clone() {
            // Re-resolve & load if no active decoder is loaded (startup last_track, error, or EOF)
            self.start_playback_for_track(track, false);
        }
        self.sync_discord_presence();
        self.needs_repaint = true;
    }

    fn play_next(&mut self) {
        if self.queue.is_empty() {
            return;
        }
        let cur = self.queue_index.unwrap_or(0);
        let next_idx = if self.settings.shuffle && self.queue.len() > 1 {
            let mut idx = cur;
            while idx == cur {
                idx = rand::random::<usize>() % self.queue.len();
            }
            Some(idx)
        } else if cur + 1 < self.queue.len() {
            Some(cur + 1)
        } else if self.settings.repeat_mode == RepeatMode::All {
            Some(0)
        } else {
            None
        };

        if let Some(idx) = next_idx {
            self.queue_index = Some(idx);
            let track = self.queue[idx].clone();
            self.start_playback_for_track(track, true);
        }
    }

    fn play_prev(&mut self) {
        if self.audio.position_secs() > 4.0 {
            self.seek_or_restart_at(0.0);
            return;
        }
        if self.queue.is_empty() {
            return;
        }
        let cur = self.queue_index.unwrap_or(0);
        let prev_idx = if cur > 0 {
            cur - 1
        } else if self.settings.repeat_mode == RepeatMode::All {
            self.queue.len() - 1
        } else {
            0
        };
        self.queue_index = Some(prev_idx);
        let track = self.queue[prev_idx].clone();
        self.start_playback_for_track(track, true);
    }

    fn adjust_volume(&mut self, delta: f32) {
        self.settings.volume = (self.settings.volume + delta).clamp(0.0, 1.0);
        if self.settings.volume > 0.0 && self.settings.muted {
            self.settings.muted = false;
            self.audio.set_muted(false);
        }
        self.audio.set_volume(self.settings.volume);
        self.save_settings();
        self.show_toast(format!("Volume {}%", (self.settings.volume * 100.0).round() as u32));
    }

    fn toggle_mute(&mut self) {
        self.settings.muted = !self.settings.muted;
        self.audio.set_muted(self.settings.muted);
        self.save_settings();
    }

    fn toggle_like_current(&mut self) {
        if !self.ytm.is_logged_in() {
            self.show_toast("Sign in to like songs");
            return;
        }
        if self.settings.offline_mode {
            self.show_toast("Unavailable while offline");
            return;
        }
        let Some(ref mut track) = self.current_track else {
            return;
        };
        let new_liked = !track.is_liked.unwrap_or(false);
        track.is_liked = Some(new_liked);
        let vid = track.video_id.clone();
        let ytm = self.ytm.clone();
        let tx = self.async_tx.clone();
        self.rt.spawn(async move {
            let res = ytm.set_like_status(&vid, new_liked).await.map(|_| (vid, new_liked));
            let _ = tx.send(AsyncMsg::LikeResult(res));
        });
        self.needs_repaint = true;
    }

    fn toggle_window_visibility(&mut self) {
        if let Some(ref win) = self.window {
            if self.window_visible {
                win.set_visible(false);
                self.window_visible = false;
            } else {
                self.window_visible = true;
                self.needs_repaint = true;
                win.set_visible(true);
                win.set_minimized(false);
                win.focus_window();
                // Immediately paint dark framebuffer on restore to prevent any white flicker
                self.render_frame();
            }
        }
    }

    fn show_window(&mut self) {
        if let Some(ref win) = self.window {
            self.window_visible = true;
            self.needs_repaint = true;
            win.set_visible(true);
            win.set_minimized(false);
            win.focus_window();
            self.render_frame();
        }
    }

    fn execute_keybind_action(&mut self, action: KeybindAction) {
        match action {
            KeybindAction::PlayPause => self.toggle_play_pause(),
            KeybindAction::NextTrack => self.play_next(),
            KeybindAction::PrevTrack => self.play_prev(),
            KeybindAction::VolumeUp => self.adjust_volume(0.05),
            KeybindAction::VolumeDown => self.adjust_volume(-0.05),
            KeybindAction::MuteToggle => self.toggle_mute(),
            KeybindAction::SeekForward => {
                let target = (self.audio.position_secs() + 10.0)
                    .min(self.audio.duration_secs().max(0.0));
                self.seek_or_restart_at(target);
            }
            KeybindAction::SeekBackward => {
                let target = (self.audio.position_secs() - 10.0).max(0.0);
                self.seek_or_restart_at(target);
            }
            KeybindAction::LikeToggle => self.toggle_like_current(),
            KeybindAction::ShowHideWindow => self.toggle_window_visibility(),
            KeybindAction::ShowPopup => {
                if let Some(track) = self.current_track.clone() {
                    let off = self.current_is_offline;
                    let playing = self.audio.is_playing();
                    let art = self.images.get_raw(
                        track.local_thumb_path.as_deref(),
                        track.thumbnail_url.as_deref(),
                    );
                    let artist = track.artist_display();
                    self.popup.show(PopupPayload {
                        title: track.title,
                        artist,
                        album: track.album,
                        is_offline: off,
                        is_playing: playing,
                        accent_rgb: self.settings.accent.rgb(),
                        art,
                        settings: self.settings.popup.clone(),
                    });
                }
            }
        }
    }

    fn poll_background_events(&mut self) {
        // Debounced live search suggestions while typing (~140ms after last keystroke)
        if let Some((ref q, at)) = self.pending_suggest {
            if at.elapsed() >= Duration::from_millis(140) {
                let query = q.clone();
                self.pending_suggest = None;
                if !self.settings.offline_mode
                    && !query.is_empty()
                    && !query.eq_ignore_ascii_case(&self.last_suggest_query)
                {
                    self.last_suggest_query = query.clone();
                    self.search_suggest_loading = true;
                    let ytm = self.ytm.clone();
                    let tx = self.async_tx.clone();
                    self.rt.spawn(async move {
                        let sugg = ytm
                            .get_search_suggestions(&query)
                            .await
                            .unwrap_or_else(|_| crate::model::SearchSuggestions {
                                query: query.clone(),
                                ..Default::default()
                            });
                        let _ = tx.send(AsyncMsg::SearchSuggestionsLoaded(sugg));
                    });
                }
            }
        }

        while let Ok(msg) = self.async_rx.try_recv() {
            self.needs_repaint = true;
            match msg {
                AsyncMsg::HomeLoaded { request_id, result } => {
                    if request_id != self.home_request_id {
                        continue;
                    }
                    self.home_loading = false;
                    match result {
                        Ok(page) => {
                            if !page.chips.is_empty() {
                                self.home_chips = page.chips;
                            }
                            self.home_shelves = page.shelves;
                            self.home_continuation = page.continuation;
                            self.home_loading_more = self.home_continuation.is_some();
                            self.home_backdrop_url = page.backdrop_url;
                            self.home_error = None;
                        }
                        Err(e) => {
                            self.home_loading_more = false;
                            self.home_error = Some(e);
                        }
                    }
                }
                AsyncMsg::HomeContinuationLoaded {
                    request_id,
                    shelves,
                    continuation,
                    done,
                } => {
                    if request_id != self.home_request_id {
                        continue;
                    }
                    self.home_shelves.extend(shelves);
                    self.home_continuation = continuation;
                    if done {
                        self.home_loading_more = false;
                    }
                }
                AsyncMsg::ExploreLoaded(res) => {
                    self.explore_loading = false;
                    if let Ok(shelves) = res {
                        if self.explore_category_title.is_none() {
                            self.explore_root_shelves = shelves.clone();
                        }
                        self.explore_shelves = shelves;
                    }
                }
                AsyncMsg::SearchLoaded(res) => {
                    self.search_loading = false;
                    match res {
                        Ok(r) => self.search_results = Some(r),
                        Err(e) => self.show_toast(format!("Search failed: {e}")),
                    }
                }
                AsyncMsg::SearchSuggestionsLoaded(sugg) => {
                    self.search_suggest_loading = false;
                    if sugg.query.eq_ignore_ascii_case(self.search_input.trim()) {
                        self.search_suggestions = sugg;
                    }
                }
                AsyncMsg::LyricsLoaded { video_id, result } => {
                    if self.current_track.as_ref().map(|t| t.video_id.as_str())
                        == Some(video_id.as_str())
                    {
                        self.lyrics_loading = false;
                    }
                    if let Ok(opt_lyrics) = result {
                        if self.lyrics_cache.len() >= 32 {
                            self.lyrics_cache.clear();
                        }
                        self.lyrics_cache.insert(video_id, opt_lyrics);
                    }
                }
                AsyncMsg::RelatedLoaded { video_id, result } => {
                    if self.current_track.as_ref().map(|t| t.video_id.as_str())
                        == Some(video_id.as_str())
                    {
                        self.related_loading = false;
                    }
                    if let Ok(opt_rel) = result {
                        if self.related_cache.len() >= 24 {
                            self.related_cache.clear();
                        }
                        self.related_cache.insert(video_id, opt_rel);
                    }
                }
                AsyncMsg::ArtistLoaded(res) => {
                    self.artist_loading = false;
                    match res {
                        Ok(detail) => {
                            self.artist_detail = Some(detail);
                        }
                        Err(e) => {
                            self.show_toast(format!("Failed loading artist: {e}"));
                        }
                    }
                }
                AsyncMsg::PlaylistCreated(res) => match res {
                    Ok((title, pid)) => {
                        self.show_toast(format!("Created playlist \"{title}\""));
                        self.trigger_load_library();
                        if !pid.is_empty() {
                            if let Some(pending) = self.save_to_playlist_tracks.take() {
                                let vids: Vec<String> =
                                    pending.iter().map(|t| t.video_id.clone()).collect();
                                let ytm = self.ytm.clone();
                                let tx = self.async_tx.clone();
                                let pl_title = title.clone();
                                self.rt.spawn(async move {
                                    let count = vids.len();
                                    let result = ytm.add_tracks_to_playlist(&pid, &vids).await;
                                    let _ = tx.send(AsyncMsg::TracksAddedToPlaylist {
                                        playlist_title: pl_title,
                                        count,
                                        result,
                                    });
                                });
                            }
                        }
                    }
                    Err(e) => self.show_toast(format!("Create playlist failed: {e}")),
                },
                AsyncMsg::TracksAddedToPlaylist {
                    playlist_title,
                    count,
                    result,
                } => match result {
                    Ok(()) => {
                        let w = if count == 1 { "song" } else { "songs" };
                        self.show_toast(format!("Saved {count} {w} to \"{playlist_title}\""));
                    }
                    Err(e) => self.show_toast(format!("Save to playlist failed: {e}")),
                },
                AsyncMsg::ArtistSubscribed {
                    channel_id,
                    subscribed,
                    result,
                } => match result {
                    Ok(()) => {
                        if let Some(ref mut art) = self.artist_detail {
                            if art.channel_id.as_deref() == Some(channel_id.as_str()) {
                                art.subscribed = subscribed;
                            }
                        }
                        self.show_toast(if subscribed {
                            "Subscribed"
                        } else {
                            "Unsubscribed"
                        });
                    }
                    Err(e) => self.show_toast(format!("Subscription failed: {e}")),
                },
                AsyncMsg::DislikeResult(res) => match res {
                    Ok((_, disliked)) => {
                        self.show_toast(if disliked {
                            "Marked as disliked"
                        } else {
                            "Removed dislike"
                        });
                    }
                    Err(e) => self.show_toast(format!("Failed: {e}")),
                },
                AsyncMsg::PlaylistLoaded(res) => {
                    self.playlist_loading = false;
                    match res {
                        Ok(detail) => {
                            let autoplay = self.pending_browse_autoplay.take();
                            let tracks_for_play = if let Some((ref target_id, shuffle)) = autoplay {
                                if target_id == &detail.browse_id
                                    || format!("VL{target_id}") == detail.browse_id
                                {
                                    Some((detail.tracks.clone(), shuffle))
                                } else {
                                    None
                                }
                            } else {
                                None
                            };
                            self.playlist_sort = PlaylistSort::Default;
                            self.playlist_menu_open = false;
                            self.playlist_find_open = false;
                            self.playlist_find_query.clear();
                            self.playlist_edit_open = false;
                            self.playlist_privacy_menu_open = false;
                            self.playlist_voting_menu_open = false;
                            self.playlist_share_open = false;
                            self.playlist_confirm_delete = false;
                            self.playlist_detail = Some(detail);
                            if let Some((tracks, shuffle)) = tracks_for_play {
                                if !tracks.is_empty() {
                                    self.play_track_list(tracks, 0, shuffle);
                                }
                            }
                        }
                        Err(e) => {
                            self.pending_browse_autoplay = None;
                            self.show_toast(format!("Failed loading playlist: {e}"));
                        }
                    }
                }
                AsyncMsg::PlaylistMixLoaded(res) => match res {
                    Ok(tracks) if !tracks.is_empty() => {
                        self.play_track_list(tracks, 0, false);
                    }
                    Ok(_) => self.show_toast("Could not start mix for this playlist"),
                    Err(e) => self.show_toast(format!("Mix error: {e}")),
                },
                AsyncMsg::PlaylistEdited {
                    browse_id,
                    title,
                    description,
                    result,
                } => match result {
                    Ok(()) => {
                        if let Some(ref mut d) = self.playlist_detail {
                            if d.browse_id == browse_id {
                                d.title = title.clone();
                                d.description = if description.is_empty() {
                                    None
                                } else {
                                    Some(description)
                                };
                            }
                        }
                        self.show_toast(format!("Updated \"{title}\""));
                        self.trigger_load_library();
                    }
                    Err(e) => self.show_toast(format!("Edit failed: {e}")),
                },
                AsyncMsg::PlaylistDeleted {
                    browse_id,
                    title,
                    result,
                } => match result {
                    Ok(()) => {
                        self.settings.pinned_playlists.retain(|id| id != &browse_id);
                        self.save_settings();
                        if self.playlist_detail.as_ref().map(|d| &d.browse_id) == Some(&browse_id) {
                            self.playlist_detail = None;
                            self.active_tab = NavTab::Library;
                        }
                        self.show_toast(format!("Deleted \"{title}\""));
                        self.trigger_load_library();
                    }
                    Err(e) => self.show_toast(format!("Delete failed: {e}")),
                },
                AsyncMsg::LibraryLoaded(res) => {
                    self.library_loading = false;
                    match res {
                        Ok(data) => {
                            self.session_expired = false;
                            self.library_data = data;
                        }
                        Err(e) if e == "SESSION_EXPIRED" => {
                            self.session_expired = true;
                            self.library_data = LibraryData::default();
                            self.settings.account_info = None;
                            self.ytm.set_auth(None);
                            let _ = clear_credentials();
                            self.save_settings();
                            self.show_toast("Session expired — please sign in again");
                        }
                        Err(e) => self.show_toast(format!("Library error: {e}")),
                    }
                }
                AsyncMsg::RadioLoaded {
                    seed_video_id,
                    tracks,
                } => {
                    if self.current_track.as_ref().map(|t| t.video_id.as_str())
                        == Some(seed_video_id.as_str())
                    {
                        for t in tracks {
                            if !self.queue.iter().any(|q| q.video_id == t.video_id) {
                                self.queue.push(t);
                            }
                        }
                    }
                }
                AsyncMsg::StreamResolved {
                    request_id,
                    track,
                    resume_at_secs,
                    result,
                } => {
                    if request_id != self.stream_request_counter {
                        continue;
                    }
                    self.loading_track = false;
                    self.loading_started_at = None;
                    match result {
                        Ok(stream) => {
                            let wait_for_video = self.player_overlay_open
                                && self.video_mode
                                && !self.settings.offline_mode
                                && self.video.current_texture().is_none();
                            let gen = self.audio.load_and_play(
                                AudioSourceSpec::HttpStream {
                                    url: stream.url,
                                    user_agent: stream.user_agent,
                                    extension: stream.extension,
                                    content_length: stream.content_length,
                                    duration_ms: stream.duration_ms,
                                    loudness_db: stream.loudness_db,
                                },
                                !wait_for_video,
                            );
                            self.current_generation = gen;
                            if wait_for_video {
                                self.awaiting_video_first_frame = Some(Instant::now());
                            } else {
                                self.awaiting_video_first_frame = None;
                            }
                            if let Some(sec) = resume_at_secs {
                                self.pending_seek_after_load = Some((gen, sec));
                            }
                        }
                        Err(err) => {
                            self.show_toast(format!("Playback failed for {}: {err}", track.title));
                        }
                    }
                }
                AsyncMsg::VideoStreamResolved {
                    request_id,
                    video_id,
                    result,
                } => {
                    if request_id != self.video_request_counter {
                        continue;
                    }
                    self.video_loading = false;
                    if !self.player_overlay_open || !self.video_mode {
                        continue;
                    }
                    if self.current_track.as_ref().map(|t| t.video_id.as_str())
                        != Some(video_id.as_str())
                    {
                        continue;
                    }
                    match result {
                        Ok(bundle) => {
                            self.video_stream_bundle = Some(bundle);
                            self.restart_video_with_current_bundle();
                        }
                        Err(e) => {
                            log::warn!("Video stream unavailable for {video_id}: {e}");
                            self.video_active_for_id = None;
                            self.video_stream_bundle = None;
                            if self.awaiting_video_first_frame.take().is_some() {
                                self.audio.play();
                            }
                            self.show_toast("Music video unavailable for this track");
                        }
                    }
                }
                AsyncMsg::AuthVerified {
                    cookie_header,
                    auth_user,
                    result,
                } => {
                    self.auth_busy = false;
                    self.login_cancel = None;
                    match result {
                        Ok(info) => {
                            let creds = StoredCredentials {
                                cookie_header,
                                auth_user_index: auth_user,
                            };
                            if let Err(e) = save_credentials(&creds) {
                                self.auth_status_msg = Some((false, format!("Signed in, save failed: {e}")));
                            } else {
                                self.auth_status_msg = Some((true, format!("Signed in as {}", info.name)));
                            }
                            let name = info.name.clone();
                            self.session_expired = false;
                            self.settings.account_info = Some(info);
                            self.settings.auth_user_index = auth_user;
                            self.save_settings();
                            self.show_toast(format!("Signed in as {name}"));
                            self.trigger_load_home();
                            self.trigger_load_library();
                        }
                        Err(err) => {
                            self.ytm.set_auth(None);
                            self.auth_status_msg = Some((false, err.clone()));
                            self.show_toast(err);
                        }
                    }
                }
                AsyncMsg::LikeResult(res) => match res {
                    Ok((_, liked)) => {
                        self.show_toast(if liked {
                            "Added to Liked Music"
                        } else {
                            "Removed from Liked Music"
                        });
                    }
                    Err(e) => self.show_toast(format!("Failed: {e}")),
                },
            }
        }

        while let Some(ev) = self.audio.try_recv_event() {
            self.needs_repaint = true;
            match ev {
                AudioEvent::Loaded {
                    generation,
                    duration_ms,
                } => {
                    if generation == self.current_generation {
                        if duration_ms > 0 {
                            if let Some(ref mut t) = self.current_track {
                                t.duration_secs = Some(duration_ms / 1000);
                            }
                        }
                        if let Some((seek_gen, sec)) = self.pending_seek_after_load.take() {
                            if seek_gen == generation && sec > 0.5 {
                                self.audio.seek(sec);
                            }
                        }
                        self.sync_discord_presence();
                    }
                }
                AudioEvent::StreamStalled {
                    generation,
                    position_secs,
                } => {
                    if generation != self.current_generation {
                        continue;
                    }
                    if self.current_is_offline {
                        if self.stall_recoveries < 1 {
                            if let Some(track) = self.current_track.clone() {
                                let next_rec = self.stall_recoveries + 1;
                                self.start_playback_for_track_at(track, false, Some(position_secs));
                                self.stall_recoveries = next_rec;
                            }
                        } else {
                            self.show_toast("Local track playback interrupted");
                        }
                        continue;
                    }
                    if self.stall_recoveries < 2 {
                        if let Some(track) = self.current_track.clone() {
                            self.stall_recoveries += 1;
                            self.loading_track = true;
                            self.loading_started_at = Some(Instant::now());
                            self.stream_request_counter += 1;
                            let req_id = self.stream_request_counter;
                            let ytm = self.ytm.clone();
                            let quality = self.settings.audio_quality;
                            // Alternate container format on retry for maximum resilience
                            let prefer_m4a = if self.stall_recoveries == 1 {
                                !self.settings.prefer_m4a_downloads
                            } else {
                                self.settings.prefer_m4a_downloads
                            };
                            let tx = self.async_tx.clone();
                            let vid = track.video_id.clone();
                            self.rt.spawn(async move {
                                let res = ytm.resolve_audio_stream(&vid, quality, prefer_m4a).await;
                                let _ = tx.send(AsyncMsg::StreamResolved {
                                    request_id: req_id,
                                    track,
                                    resume_at_secs: Some(position_secs),
                                    result: res,
                                });
                            });
                        }
                    } else {
                        self.show_toast("Stream interrupted — skipping to next track");
                        self.play_next();
                    }
                }
                AudioEvent::TrackEnded { generation } => {
                    if generation != self.current_generation {
                        continue;
                    }
                    if self.settings.repeat_mode == RepeatMode::One {
                        if let Some(track) = self.current_track.clone() {
                            self.start_playback_for_track(track, false);
                        }
                    } else {
                        self.play_next();
                    }
                }
                AudioEvent::Error {
                    generation,
                    message,
                } => {
                    if generation != self.current_generation {
                        continue;
                    }
                    // If a local file failed while online, automatically fall back to streaming online;
                    // for online streams, retry with flipped container format (M4A <-> Opus) & fresh visitorData!
                    if !self.settings.offline_mode && self.stall_recoveries < 2 {
                        if let Some(mut track) = self.current_track.clone() {
                            track.local_audio_path = None;
                            self.current_is_offline = false;
                            self.stall_recoveries += 1;
                            self.loading_track = true;
                            self.loading_started_at = Some(Instant::now());
                            self.stream_request_counter += 1;
                            let req_id = self.stream_request_counter;
                            let ytm = self.ytm.clone();
                            let quality = self.settings.audio_quality;
                            let prefer_m4a = if self.stall_recoveries == 1 {
                                !self.settings.prefer_m4a_downloads
                            } else {
                                self.settings.prefer_m4a_downloads
                            };
                            let tx = self.async_tx.clone();
                            let vid = track.video_id.clone();
                            self.rt.spawn(async move {
                                let _ = ytm.refresh_visitor_data().await;
                                let res = ytm.resolve_audio_stream(&vid, quality, prefer_m4a).await;
                                let _ = tx.send(AsyncMsg::StreamResolved {
                                    request_id: req_id,
                                    track,
                                    resume_at_secs: None,
                                    result: res,
                                });
                            });
                            continue;
                        }
                    }
                    self.loading_track = false;
                    self.loading_started_at = None;
                    self.show_toast(format!("Playback error: {message}"));
                }
            }
        }

        while let Some(ev) = self.offline.try_recv_event() {
            self.needs_repaint = true;
            if let OfflineEvent::Progress {
                status: crate::model::DownloadStatus::Completed,
                ..
            } = ev
            {
                self.show_toast("Saved to Downloads");
            }
        }

        if self.video.is_active() {
            let pos_ms = (self.audio.position_secs().max(0.0) * 1000.0) as u64;
            self.video.sync_audio_clock(pos_ms, self.audio.is_playing());
            if self.video.poll_texture(&self.egui_ctx) {
                if self.awaiting_video_first_frame.take().is_some() {
                    // Frame #1 is ready on screen — start audio on the exact same millisecond!
                    self.audio.play();
                }
                self.needs_repaint = true;
            }
        }
        if let Some(started) = self.awaiting_video_first_frame {
            if started.elapsed() >= Duration::from_secs(12) || (!self.video.is_active() && !self.video_loading) {
                self.awaiting_video_first_frame = None;
                self.audio.play();
            }
        }

        if self.images.poll(&self.egui_ctx) {
            self.needs_repaint = true;
            if let Some(ref pending_vid) = self.pending_popup_art_for.clone() {
                if let Some(ref cur) = self.current_track {
                    if &cur.video_id == pending_vid {
                        if let Some(art) = self.images.get_raw(
                            cur.local_thumb_path.as_deref(),
                            cur.thumbnail_url.as_deref(),
                        ) {
                            self.pending_popup_art_for = None;
                            self.popup.show(PopupPayload {
                                title: cur.title.clone(),
                                artist: cur.artist_display(),
                                album: cur.album.clone(),
                                is_offline: self.current_is_offline,
                                is_playing: self.audio.is_playing(),
                                accent_rgb: self.settings.accent.rgb(),
                                art: Some(art),
                                settings: self.settings.popup.clone(),
                            });
                        }
                    }
                }
            }
        }

        while let Some(act) = self.popup.try_recv_action() {
            match act {
                PopupAction::PrevTrack => self.play_prev(),
                PopupAction::PlayPause => self.toggle_play_pause(),
                PopupAction::NextTrack => self.play_next(),
                PopupAction::FocusApp => self.show_window(),
            }
        }

        while let Some(act) = self.hotkeys.try_recv_action() {
            self.execute_keybind_action(act);
        }

        while let Some(ev) = self.tray.try_recv() {
            match ev {
                TrayEvent::ShowHide => self.toggle_window_visibility(),
                TrayEvent::PlayPause => self.toggle_play_pause(),
                TrayEvent::NextTrack => self.play_next(),
                TrayEvent::PrevTrack => self.play_prev(),
                TrayEvent::Quit => {
                    self.save_settings();
                    self.should_exit = true;
                }
            }
        }
    }

    fn process_intents(&mut self, intents: Vec<UiIntent>) {
        for intent in intents {
            self.needs_repaint = true;
            match intent {
                UiIntent::PlayTrack { track, start_radio } => {
                    self.queue_source_label = if start_radio {
                        format!("{} Mix", track.title)
                    } else {
                        track.title.clone()
                    };
                    self.play_single_track(track, start_radio);
                }
                UiIntent::PlayList {
                    tracks,
                    start_index,
                    shuffle,
                } => {
                    self.queue_source_label = match self.active_tab {
                        NavTab::Playlist => self
                            .playlist_detail
                            .as_ref()
                            .map(|d| d.title.clone())
                            .unwrap_or_else(|| "Playlist".to_string()),
                        NavTab::Artist => self
                            .artist_detail
                            .as_ref()
                            .map(|a| format!("{} — Top songs", a.name))
                            .unwrap_or_else(|| "Artist".to_string()),
                        NavTab::Downloads => "Downloads".to_string(),
                        NavTab::Library => "Liked Music".to_string(),
                        _ => "Queue".to_string(),
                    };
                    self.play_track_list(tracks, start_index, shuffle);
                }
                UiIntent::PlayNextTrack(track) => {
                    let insert_at = self
                        .queue_index
                        .map(|i| (i + 1).min(self.queue.len()))
                        .unwrap_or(0);
                    self.show_toast(format!("Playing \"{}\" next", track.title));
                    self.queue.insert(insert_at, track);
                }
                UiIntent::AddToQueue(track) => {
                    self.show_toast(format!("Added \"{}\" to queue", track.title));
                    self.queue.push(track);
                }
                UiIntent::StartTrackMix(track) => {
                    self.queue_source_label = format!("{} Mix", track.title);
                    self.play_single_track(track, true);
                }
                UiIntent::ToggleLikeTrack(track) => {
                    if !self.ytm.is_logged_in() {
                        self.show_toast("Sign in to like songs");
                    } else if self.settings.offline_mode {
                        self.show_toast("Unavailable while offline");
                    } else {
                        let new_liked = !track.is_liked.unwrap_or(false);
                        if let Some(ref mut cur) = self.current_track {
                            if cur.video_id == track.video_id {
                                cur.is_liked = Some(new_liked);
                                if new_liked {
                                    cur.is_disliked = Some(false);
                                }
                            }
                        }
                        let vid = track.video_id.clone();
                        let ytm = self.ytm.clone();
                        let tx = self.async_tx.clone();
                        self.rt.spawn(async move {
                            let res = ytm
                                .set_like_status(&vid, new_liked)
                                .await
                                .map(|_| (vid, new_liked));
                            let _ = tx.send(AsyncMsg::LikeResult(res));
                        });
                    }
                }
                UiIntent::ToggleDislikeTrack(track) => {
                    if !self.ytm.is_logged_in() {
                        self.show_toast("Sign in to dislike songs");
                    } else if self.settings.offline_mode {
                        self.show_toast("Unavailable while offline");
                    } else {
                        let new_disliked = !track.is_disliked.unwrap_or(false);
                        if let Some(ref mut cur) = self.current_track {
                            if cur.video_id == track.video_id {
                                cur.is_disliked = Some(new_disliked);
                                if new_disliked {
                                    cur.is_liked = Some(false);
                                }
                            }
                        }
                        let vid = track.video_id.clone();
                        let ytm = self.ytm.clone();
                        let tx = self.async_tx.clone();
                        self.rt.spawn(async move {
                            let res = ytm
                                .set_dislike_status(&vid, new_disliked)
                                .await
                                .map(|_| (vid, new_disliked));
                            let _ = tx.send(AsyncMsg::DislikeResult(res));
                        });
                    }
                }
                UiIntent::OpenTrackMenu { track, anchor } => {
                    self.track_menu = Some((track, anchor));
                }
                UiIntent::OpenSaveToPlaylist(tracks) => {
                    if !self.ytm.is_logged_in() {
                        self.show_toast("Sign in to save to playlists");
                    } else if self.settings.offline_mode {
                        self.show_toast("Unavailable while offline");
                    } else {
                        if self.library_data.playlists.is_empty() && !self.library_loading {
                            self.trigger_load_library();
                        }
                        self.save_to_playlist_tracks = Some(tracks);
                    }
                }
                UiIntent::AddTracksToPlaylist {
                    browse_id,
                    playlist_title,
                    tracks,
                } => {
                    let vids: Vec<String> = tracks.iter().map(|t| t.video_id.clone()).collect();
                    let count = vids.len();
                    let ytm = self.ytm.clone();
                    let tx = self.async_tx.clone();
                    self.rt.spawn(async move {
                        let result = ytm.add_tracks_to_playlist(&browse_id, &vids).await;
                        let _ = tx.send(AsyncMsg::TracksAddedToPlaylist {
                            playlist_title,
                            count,
                            result,
                        });
                    });
                }
                UiIntent::OpenCreatePlaylistModal => {
                    if !self.ytm.is_logged_in() {
                        self.show_toast("Sign in to create playlists");
                    } else if self.settings.offline_mode {
                        self.show_toast("Unavailable while offline");
                    } else {
                        self.create_playlist_title.clear();
                        self.create_playlist_desc.clear();
                        self.create_playlist_privacy = "Unlisted".to_string();
                        self.create_playlist_open = true;
                    }
                }
                UiIntent::CreatePlaylist {
                    title,
                    description,
                    privacy,
                } => {
                    let ytm = self.ytm.clone();
                    let tx = self.async_tx.clone();
                    self.rt.spawn(async move {
                        let res = ytm
                            .create_playlist(&title, &description, &privacy)
                            .await
                            .map(|pid| (title, pid));
                        let _ = tx.send(AsyncMsg::PlaylistCreated(res));
                    });
                }
                UiIntent::ToggleSubscribeArtist {
                    channel_id,
                    subscribe,
                } => {
                    if !self.ytm.is_logged_in() {
                        self.show_toast("Sign in to subscribe to artists");
                    } else if self.settings.offline_mode {
                        self.show_toast("Unavailable while offline");
                    } else {
                        let ytm = self.ytm.clone();
                        let tx = self.async_tx.clone();
                        self.rt.spawn(async move {
                            let result = ytm.set_artist_subscribed(&channel_id, subscribe).await;
                            let _ = tx.send(AsyncMsg::ArtistSubscribed {
                                channel_id,
                                subscribed: subscribe,
                                result,
                            });
                        });
                    }
                }
                UiIntent::ShareTrack(track) => {
                    let url = format!("https://music.youtube.com/watch?v={}", track.video_id);
                    self.egui_ctx.copy_text(url);
                    self.show_toast(format!("Copied link for \"{}\"", track.title));
                }
                UiIntent::DownloadTrack(track) => {
                    self.offline.start_download(
                        self.rt.handle(),
                        self.ytm.clone(),
                        track.clone(),
                        self.settings.audio_quality,
                        self.settings.prefer_m4a_downloads,
                    );
                    self.show_toast(format!("Downloading \"{}\"...", track.title));
                }
                UiIntent::DownloadMany(tracks) => {
                    let mut count = 0usize;
                    for t in tracks {
                        if !self.offline.is_downloaded(&t.video_id) {
                            self.offline.start_download(
                                self.rt.handle(),
                                self.ytm.clone(),
                                t,
                                self.settings.audio_quality,
                                self.settings.prefer_m4a_downloads,
                            );
                            count += 1;
                        }
                    }
                    self.show_toast(format!("Downloading {count} songs"));
                }
                UiIntent::DownloadPlaylist(detail) => {
                    let title = detail.title.clone();
                    let queued = self.offline.start_download_playlist(
                        self.rt.handle(),
                        self.ytm.clone(),
                        detail,
                        self.settings.audio_quality,
                        self.settings.prefer_m4a_downloads,
                    );
                    if queued > 0 {
                        self.show_toast(format!("Downloading \"{title}\" ({queued} songs)"));
                    } else {
                        self.show_toast(format!("Saved \"{title}\" to Downloads"));
                    }
                }
                UiIntent::OpenOfflinePlaylist(browse_id) => {
                    if let Some(detail) = self.offline.get_offline_playlist_detail(&browse_id) {
                        self.player_overlay_open = false;
                        self.active_tab = NavTab::Playlist;
                        self.playlist_loading = false;
                        self.playlist_sort = PlaylistSort::Default;
                        self.playlist_menu_open = false;
                        self.playlist_find_open = false;
                        self.playlist_find_query.clear();
                        self.playlist_edit_open = false;
                        self.playlist_share_open = false;
                        self.playlist_confirm_delete = false;
                        self.playlist_detail = Some(detail);
                    }
                }
                UiIntent::DeleteOfflinePlaylist(browse_id) => {
                    self.offline.delete_playlist(&browse_id);
                    self.show_toast("Removed playlist from downloads");
                }
                UiIntent::DeleteOffline(video_id) => {
                    self.offline.delete_track(&video_id);
                    self.show_toast("Removed from downloads");
                }
                UiIntent::OpenBrowse { browse_id } => {
                    self.pending_browse_autoplay = None;
                    self.trigger_open_browse(browse_id);
                }
                UiIntent::PlayBrowse { browse_id, shuffle } => {
                    self.pending_browse_autoplay = Some((browse_id.clone(), shuffle));
                    self.trigger_open_browse(browse_id);
                }
                UiIntent::PlayNextMany(tracks) => {
                    if !tracks.is_empty() {
                        let count = tracks.len();
                        let insert_at = self.queue_index.map(|i| (i + 1).min(self.queue.len())).unwrap_or(0);
                        for (offset, t) in tracks.into_iter().enumerate() {
                            self.queue.insert(insert_at + offset, t);
                        }
                        self.show_toast(format!("Playing {count} tracks next"));
                    }
                }
                UiIntent::AddManyToQueue(tracks) => {
                    if !tracks.is_empty() {
                        let count = tracks.len();
                        self.queue.extend(tracks);
                        self.show_toast(format!("Added {count} tracks to queue"));
                    }
                }
                UiIntent::StartPlaylistMix {
                    browse_id,
                    fallback_seed,
                } => {
                    if self.settings.offline_mode {
                        self.show_toast("Unavailable while offline");
                    } else {
                        self.show_toast("Starting mix...");
                        let ytm = self.ytm.clone();
                        let tx = self.async_tx.clone();
                        self.rt.spawn(async move {
                            let mut res = ytm.get_playlist_radio(&browse_id).await;
                            let empty = res.as_ref().map(|v| v.is_empty()).unwrap_or(true);
                            if empty {
                                if let Some(vid) = fallback_seed {
                                    res = ytm.get_radio_queue(&vid).await;
                                }
                            }
                            let _ = tx.send(AsyncMsg::PlaylistMixLoaded(res));
                        });
                    }
                }
                UiIntent::CopyText { text, toast } => {
                    self.egui_ctx.copy_text(text);
                    self.show_toast(toast);
                }
                UiIntent::SavePlaylistExternal(browse_id) => {
                    let url = if let Some(list_id) = browse_id.strip_prefix("VL") {
                        format!("https://music.youtube.com/playlist?list={list_id}")
                    } else {
                        format!("https://music.youtube.com/browse/{browse_id}")
                    };
                    crate::config::open_in_shell(&url);
                    self.show_toast("Opened playlist on YouTube Music");
                }
                UiIntent::EditPlaylist {
                    browse_id,
                    title,
                    description,
                    privacy,
                } => {
                    if !self.ytm.is_logged_in() {
                        self.show_toast("Sign in to edit playlists");
                    } else {
                        let ytm = self.ytm.clone();
                        let tx = self.async_tx.clone();
                        self.rt.spawn(async move {
                            let res = ytm
                                .edit_playlist(&browse_id, &title, &description, &privacy)
                                .await;
                            let _ = tx.send(AsyncMsg::PlaylistEdited {
                                browse_id,
                                title,
                                description,
                                result: res,
                            });
                        });
                    }
                }
                UiIntent::DeletePlaylist { browse_id, title } => {
                    if !self.ytm.is_logged_in() {
                        self.show_toast("Sign in to delete playlists");
                    } else {
                        let ytm = self.ytm.clone();
                        let tx = self.async_tx.clone();
                        self.rt.spawn(async move {
                            let res = ytm.delete_playlist(&browse_id).await;
                            let _ = tx.send(AsyncMsg::PlaylistDeleted {
                                browse_id,
                                title,
                                result: res,
                            });
                        });
                    }
                }
                UiIntent::TogglePinPlaylist(browse_id) => {
                    if let Some(pos) = self
                        .settings
                        .pinned_playlists
                        .iter()
                        .position(|id| id == &browse_id)
                    {
                        self.settings.pinned_playlists.remove(pos);
                        self.show_toast("Unpinned from Listen again");
                    } else {
                        self.settings.pinned_playlists.insert(0, browse_id);
                        self.show_toast("Pinned to Listen again");
                    }
                    self.save_settings();
                }
                UiIntent::RefreshHome => self.trigger_load_home(),
                UiIntent::SelectHomeMood(chip_opt) => {
                    match chip_opt {
                        Some(chip) => {
                            self.active_mood = Some(chip.label.clone());
                            self.active_mood_params = Some(chip.params.clone());
                            // Mark selected chip immediately for crisp instant feedback
                            for c in &mut self.home_chips {
                                c.is_selected = c.label == chip.label;
                            }
                            self.home_shelves.clear();
                            self.home_backdrop_url = None;
                            self.trigger_load_home_with_params(Some(chip.params));
                        }
                        None => {
                            self.active_mood = None;
                            self.active_mood_params = None;
                            for c in &mut self.home_chips {
                                c.is_selected = false;
                            }
                            self.home_shelves.clear();
                            self.home_backdrop_url = None;
                            self.trigger_load_home_with_params(None);
                        }
                    }
                }
                UiIntent::LoadMoreHome => self.trigger_load_more_home(),
                UiIntent::RefreshExplore => self.trigger_load_explore(),
                UiIntent::OpenExploreCategory {
                    title,
                    browse_id,
                    params,
                } => self.trigger_open_explore_category(title, browse_id, params),
                UiIntent::BackToExplore => {
                    self.explore_category_title = None;
                    if !self.explore_root_shelves.is_empty() {
                        self.explore_shelves = self.explore_root_shelves.clone();
                        self.explore_loading = false;
                    } else {
                        self.trigger_load_explore();
                    }
                }
                UiIntent::RunSearch { query, filter } => self.trigger_search(query, filter),
                UiIntent::RefreshLibrary => self.trigger_load_library(),
                UiIntent::RescanDownloads => {
                    self.offline.reload_catalog();
                    self.show_toast("Rescanned downloads folder");
                }
                UiIntent::ToggleOfflineMode(enabled) => {
                    self.settings.offline_mode = enabled;
                    self.images.set_offline_mode(enabled);
                    self.save_settings();
                    if !enabled && self.home_shelves.is_empty() {
                        self.trigger_load_home();
                    }
                    self.show_toast(if enabled { "Offline mode on" } else { "Back online" });
                }
                UiIntent::RemoveQueueAt(i) => {
                    if i < self.queue.len() {
                        self.queue.remove(i);
                        if let Some(cur) = self.queue_index {
                            if i < cur {
                                self.queue_index = Some(cur - 1);
                            } else if i == cur {
                                self.queue_index = if self.queue.is_empty() {
                                    None
                                } else {
                                    Some(cur.min(self.queue.len() - 1))
                                };
                            }
                        }
                    }
                }
                UiIntent::MoveQueue { from, to } => {
                    if from < self.queue.len() && to < self.queue.len() {
                        self.queue.swap(from, to);
                        if self.queue_index == Some(from) {
                            self.queue_index = Some(to);
                        } else if self.queue_index == Some(to) {
                            self.queue_index = Some(from);
                        }
                    }
                }
                UiIntent::JumpQueue(i) => {
                    if let Some(track) = self.queue.get(i).cloned() {
                        self.queue_index = Some(i);
                        self.start_playback_for_track(track, true);
                    }
                }
                UiIntent::ClearQueue => {
                    self.queue.clear();
                    self.queue_index = None;
                }
                UiIntent::SeekTo(target) => {
                    self.seek_or_restart_at(target);
                    self.sync_discord_presence();
                }
                UiIntent::TogglePlayPause => {
                    self.toggle_play_pause();
                }
                UiIntent::SetVideoMode(enabled) => {
                    self.video_mode = enabled;
                    if !enabled && self.video_fullscreen {
                        self.set_video_fullscreen(false);
                    }
                    self.sync_video_playback_state();
                }
                UiIntent::ToggleVideoFullscreen => {
                    if self.player_overlay_open && self.video_mode {
                        let next = !self.video_fullscreen;
                        self.set_video_fullscreen(next);
                    }
                }
                UiIntent::SetVideoQuality(quality) => {
                    self.settings.video_quality = quality;
                    self.save_settings();
                    if self.player_overlay_open && self.video_mode && self.video_stream_bundle.is_some() {
                        self.restart_video_with_current_bundle();
                        self.show_toast(format!("Video quality: {}", quality.label()));
                    }
                }
                UiIntent::OpenVideoPlayer(track) => {
                    self.video_mode = true;
                    self.player_overlay_open = true;
                    self.queue_source_label = format!("{} Mix", track.title);
                    self.play_single_track(track, true);
                    self.sync_video_playback_state();
                }
                UiIntent::RefreshLyrics => {
                    self.trigger_load_lyrics_for_current();
                }
                UiIntent::RefreshRelated => {
                    self.trigger_load_related_for_current();
                }
                UiIntent::StartGoogleSignIn => {
                    if self.auth_busy {
                        continue;
                    }
                    if self.settings.offline_mode {
                        self.show_toast("Go online to sign in");
                        continue;
                    }
                    let cancel = Arc::new(AtomicBool::new(false));
                    self.login_cancel = Some(Arc::clone(&cancel));
                    self.auth_busy = true;
                    self.auth_status_msg = None;

                    let http = self.ytm.http_client().clone();
                    let ytm = self.ytm.clone();
                    let tx = self.async_tx.clone();

                    self.rt.spawn(async move {
                        match run_interactive_google_login(http, cancel).await {
                            Ok(login) => {
                                match AuthSession::parse(&login.cookie_header, login.auth_user_index) {
                                    Ok(session) => {
                                        let cookie_header = session.cookie_header.clone();
                                        let auth_user = session.auth_user_index;
                                        ytm.set_auth(Some(session));
                                        let res = ytm.verify_account().await;
                                        let _ = tx.send(AsyncMsg::AuthVerified {
                                            cookie_header,
                                            auth_user,
                                            result: res,
                                        });
                                    }
                                    Err(e) => {
                                        let _ = tx.send(AsyncMsg::AuthVerified {
                                            cookie_header: String::new(),
                                            auth_user: 0,
                                            result: Err(e),
                                        });
                                    }
                                }
                            }
                            Err(e) => {
                                let _ = tx.send(AsyncMsg::AuthVerified {
                                    cookie_header: String::new(),
                                    auth_user: 0,
                                    result: Err(e),
                                });
                            }
                        }
                    });
                }
                UiIntent::CancelGoogleSignIn => {
                    if let Some(ref c) = self.login_cancel {
                        c.store(true, Ordering::SeqCst);
                    }
                }
                UiIntent::SignOut => {
                    self.ytm.set_auth(None);
                    clear_credentials();
                    self.settings.account_info = None;
                    self.library_data = LibraryData::default();
                    self.auth_status_msg = Some((true, "Signed out".into()));
                    self.save_settings();
                    self.trigger_load_home();
                }
                UiIntent::TestPopup => {
                    let (title, artist, album, is_off, art) = if let Some(ref cur) = self.current_track {
                        (
                            cur.title.clone(),
                            cur.artist_display(),
                            cur.album.clone(),
                            self.current_is_offline,
                            self.images.get_raw(
                                cur.local_thumb_path.as_deref(),
                                cur.thumbnail_url.as_deref(),
                            ),
                        )
                    } else {
                        (
                            "Instant Crush (feat. Julian Casablancas)".to_string(),
                            "Daft Punk".to_string(),
                            Some("Random Access Memories".to_string()),
                            self.settings.offline_mode,
                            None,
                        )
                    };
                    self.popup.show(PopupPayload {
                        title,
                        artist,
                        album,
                        is_offline: is_off,
                        is_playing: self.audio.is_playing(),
                        accent_rgb: self.settings.accent.rgb(),
                        art,
                        settings: self.settings.popup.clone(),
                    });
                }
                UiIntent::StartRecordingKeybind(act) => self.recording_keybind = Some(act),
                UiIntent::CancelRecordingKeybind => self.recording_keybind = None,
                UiIntent::ClearKeybind(act) => {
                    if let Some(entry) = self.settings.keybinds.get_mut(&act) {
                        entry.combo = None;
                        entry.enabled = false;
                    }
                    self.hotkeys
                        .apply(self.settings.global_keybinds_enabled, &self.settings.keybinds);
                    self.save_settings();
                }
                UiIntent::ResetDefaultKeybinds => {
                    self.settings.keybinds = default_keybinds();
                    self.hotkeys
                        .apply(self.settings.global_keybinds_enabled, &self.settings.keybinds);
                    self.save_settings();
                    self.show_toast("Keybinds reset");
                }
                UiIntent::SettingsChanged => {
                    self.audio.set_normalize(self.settings.normalize_loudness);
                    self.images.set_max_mb(self.settings.max_thumbnail_cache_mb);
                    apply_accent_visuals(&self.egui_ctx, self.settings.accent);
                    self.save_settings();
                }
                UiIntent::HotkeysChanged => {
                    self.hotkeys
                        .apply(self.settings.global_keybinds_enabled, &self.settings.keybinds);
                    self.save_settings();
                }
                UiIntent::DiscordRpcChanged => {
                    self.discord.configure(
                        self.settings.discord_rpc_enabled,
                        &self.settings.discord_rpc_client_id,
                    );
                    self.sync_discord_presence();
                    self.save_settings();
                }
                UiIntent::ApplyDownloadDir(path_str) => {
                    let trimmed = path_str.trim();
                    if !trimmed.is_empty() {
                        let p = PathBuf::from(trimmed);
                        self.settings.download_dir = p.clone();
                        self.offline.set_download_dir(p);
                        self.save_settings();
                        self.show_toast("Downloads folder updated");
                    }
                }
                UiIntent::GoToTab(tab) => {
                    self.player_overlay_open = false;
                    self.active_tab = tab;
                }
                UiIntent::GoToSettingsSubTab(sub) => {
                    self.player_overlay_open = false;
                    self.active_tab = NavTab::Settings;
                    self.settings_subtab = sub;
                }
            }
        }
    }

    fn render_frame(&mut self) {
        let Some(win) = self.window.clone() else {
            return;
        };
        let size = win.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let Some(mut raw_input) = self.egui_winit.as_mut().map(|ew| ew.take_egui_input(&win)) else {
            return;
        };
        let ppp = win.scale_factor() as f32;
        let logical_h = size.height as f32 / ppp;
        let backdrop_total_h = (logical_h * 0.78).clamp(540.0, 860.0);
        raw_input.screen_rect = Some(Rect::from_min_size(
            pos2(0.0, 0.0),
            vec2(size.width as f32 / ppp, logical_h),
        ));

        let mut intents = Vec::new();
        let mut bar_actions: Vec<KeybindAction> = Vec::new();
        let accent = accent_color(self.settings.accent);
        let is_playing = self.audio.is_playing();
        let pos_secs = self.audio.position_secs();
        let dur_secs = self
            .audio
            .duration_secs()
            .max(
                self.current_track
                    .as_ref()
                    .and_then(|t| t.duration_secs)
                    .unwrap_or(0) as f64,
            );

        let header_backdrop = if self.player_overlay_open {
            self.current_track.as_ref().and_then(|t| {
                self.images.get_blurred_backdrop(
                    t.local_thumb_path.as_deref(),
                    t.thumbnail_url.as_deref(),
                )
            })
        } else if self.active_tab == NavTab::Home {
            self.home_backdrop_url
                .as_deref()
                .and_then(|u| self.images.get_blurred_backdrop(None, Some(u)))
        } else if self.active_tab == NavTab::Playlist {
            self.playlist_detail
                .as_ref()
                .and_then(|d| {
                    self.images
                        .get_blurred_backdrop(d.local_thumb_path.as_deref(), d.thumbnail_url.as_deref())
                })
        } else {
            None
        };

        let mut seek_target_secs: Option<f64> = None;
        let mut search_bar_rect: Option<Rect> = None;
        let mut avatar_btn_rect: Option<Rect> = None;
        let mut remove_recent_search: Option<String> = None;
        let active_video_info = self.video.active_info();
        let available_video_heights: Vec<u32> = self
            .video_stream_bundle
            .as_ref()
            .map(|b| b.available_heights())
            .unwrap_or_default();
        self.images.begin_frame();
        let full_output = self.egui_ctx.run(raw_input, |ctx| {
            // 0. True Borderless Fullscreen Video Mode (100% viewport 16:9 video + auto-hiding YouTube controls!)
            if self.video_fullscreen && self.player_overlay_open && self.video_mode {
                egui::CentralPanel::default()
                    .frame(Frame::new().fill(Color32::BLACK).inner_margin(Margin::ZERO))
                    .show(ctx, |ui| {
                        let screen = ui.max_rect();
                        let p = ui.painter();
                        p.rect_filled(screen, CornerRadius::ZERO, Color32::BLACK);

                        // Compute 16:9 letterboxed video rectangle filling 100% of the display
                        let aspect = active_video_info
                            .as_ref()
                            .filter(|i| i.width > 0 && i.height > 0)
                            .map(|i| i.width as f32 / i.height as f32)
                            .unwrap_or(16.0 / 9.0);
                        let (vw, vh) = if screen.width() / screen.height().max(1.0) > aspect {
                            let h = screen.height();
                            (h * aspect, h)
                        } else {
                            let w = screen.width();
                            (w, w / aspect)
                        };
                        let vrect = Rect::from_center_size(screen.center(), vec2(vw, vh));

                        let bg_resp = ui.interact(
                            screen,
                            ui.id().with("ytm_fs_video_click"),
                            Sense::click(),
                        );

                        if let Some(tex) = self.video.current_texture() {
                            p.image(
                                tex.id(),
                                vrect,
                                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        } else if let Some(ref track) = self.current_track {
                            if let Some(poster) = self.images.get_or_load_wide(
                                track.local_thumb_path.as_deref(),
                                track.thumbnail_url.as_deref(),
                            ) {
                                p.image(
                                    poster.id(),
                                    vrect,
                                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }
                        }

                        let show_controls = !is_playing
                            || self.video_quality_menu_open
                            || self.video_last_pointer_move.elapsed() < Duration::from_millis(2800);

                        if bg_resp.double_clicked() {
                            intents.push(UiIntent::ToggleVideoFullscreen);
                        } else if bg_resp.clicked() {
                            intents.push(UiIntent::TogglePlayPause);
                        }

                        if show_controls {
                            // Top gradient header: Track title + artist + resolution badge + Exit Fullscreen button
                            let top_h = 72.0_f32;
                            let top_rect = Rect::from_min_max(
                                screen.min,
                                pos2(screen.right(), screen.top() + top_h),
                            );
                            p.rect_filled(
                                top_rect,
                                CornerRadius::ZERO,
                                Color32::from_rgba_premultiplied(0, 0, 0, 175),
                            );

                            if let Some(ref track) = self.current_track {
                                p.text(
                                    pos2(screen.left() + 28.0, screen.top() + 24.0),
                                    egui::Align2::LEFT_CENTER,
                                    &track.title,
                                    egui::FontId::proportional(19.0),
                                    Color32::WHITE,
                                );
                                let sub = if let Some(ref info) = active_video_info {
                                    format!(
                                        "{}  ·  {} ({} {})",
                                        track.artist_display(),
                                        info.badge,
                                        info.codec,
                                        if info.is_gpu { "GPU" } else { "CPU" }
                                    )
                                } else {
                                    track.artist_display()
                                };
                                p.text(
                                    pos2(screen.left() + 28.0, screen.top() + 48.0),
                                    egui::Align2::LEFT_CENTER,
                                    sub,
                                    egui::FontId::proportional(13.0),
                                    TEXT_SECONDARY,
                                );
                            }

                            // Bottom gradient control bar
                            let bot_h = 84.0_f32;
                            let bot_rect = Rect::from_min_max(
                                pos2(screen.left(), screen.bottom() - bot_h),
                                screen.max,
                            );
                            p.rect_filled(
                                bot_rect,
                                CornerRadius::ZERO,
                                Color32::from_rgba_premultiplied(0, 0, 0, 190),
                            );

                            // Interactive full-width seek bar at top of bottom overlay
                            let seek_bar = Rect::from_min_max(
                                pos2(screen.left() + 20.0, bot_rect.top() + 10.0),
                                pos2(screen.right() - 20.0, bot_rect.top() + 26.0),
                            );
                            let seek_resp = ui.interact(
                                seek_bar,
                                ui.id().with("ytm_fs_seek"),
                                Sense::click_and_drag(),
                            );
                            let track_y = seek_bar.center().y;
                            let frac = if dur_secs > 0.1 {
                                (pos_secs / dur_secs).clamp(0.0, 1.0) as f32
                            } else {
                                0.0
                            };
                            let bar_h_px = if seek_resp.hovered() || seek_resp.dragged() { 5.0 } else { 3.5 };
                            p.rect_filled(
                                Rect::from_min_max(
                                    pos2(seek_bar.left(), track_y - bar_h_px * 0.5),
                                    pos2(seek_bar.right(), track_y + bar_h_px * 0.5),
                                ),
                                CornerRadius::same(2),
                                Color32::from_rgba_unmultiplied(255, 255, 255, 76),
                            );
                            let fill_x = seek_bar.left() + seek_bar.width() * frac;
                            p.rect_filled(
                                Rect::from_min_max(
                                    pos2(seek_bar.left(), track_y - bar_h_px * 0.5),
                                    pos2(fill_x, track_y + bar_h_px * 0.5),
                                ),
                                CornerRadius::same(2),
                                accent,
                            );
                            p.circle_filled(pos2(fill_x, track_y), if seek_resp.hovered() { 7.0 } else { 5.5 }, accent);
                            if (seek_resp.clicked() || seek_resp.dragged()) && dur_secs > 0.1 {
                                if let Some(pt) = seek_resp.interact_pointer_pos() {
                                    let f = ((pt.x - seek_bar.left()) / seek_bar.width().max(1.0)).clamp(0.0, 1.0);
                                    seek_target_secs = Some(f as f64 * dur_secs);
                                }
                            }

                            // Control row inside bottom bar
                            let ctrl_y = bot_rect.bottom() - 28.0;
                            let prev_r = Rect::from_center_size(pos2(screen.left() + 36.0, ctrl_y), Vec2::splat(34.0));
                            let pp_r = Rect::from_center_size(pos2(screen.left() + 78.0, ctrl_y), Vec2::splat(38.0));
                            let next_r = Rect::from_center_size(pos2(screen.left() + 120.0, ctrl_y), Vec2::splat(34.0));

                            let prev_resp = ui.interact(prev_r, ui.id().with("fs_prev"), Sense::click());
                            if prev_resp.hovered() {
                                p.circle_filled(prev_r.center(), 16.0, Color32::from_rgba_unmultiplied(255, 255, 255, 34));
                            }
                            paint_icon(p, prev_r.center(), 16.0, Icon::Prev, Color32::WHITE);
                            if prev_resp.clicked() {
                                bar_actions.push(KeybindAction::PrevTrack);
                            }

                            let pp_resp = ui.interact(pp_r, ui.id().with("fs_pp"), Sense::click());
                            if pp_resp.hovered() {
                                p.circle_filled(pp_r.center(), 18.0, Color32::from_rgba_unmultiplied(255, 255, 255, 34));
                            }
                            paint_icon(
                                p,
                                pp_r.center(),
                                20.0,
                                if is_playing { Icon::Pause } else { Icon::Play },
                                Color32::WHITE,
                            );
                            if pp_resp.clicked() {
                                intents.push(UiIntent::TogglePlayPause);
                            }

                            let next_resp = ui.interact(next_r, ui.id().with("fs_next"), Sense::click());
                            if next_resp.hovered() {
                                p.circle_filled(next_r.center(), 16.0, Color32::from_rgba_unmultiplied(255, 255, 255, 34));
                            }
                            paint_icon(p, next_r.center(), 16.0, Icon::Next, Color32::WHITE);
                            if next_resp.clicked() {
                                bar_actions.push(KeybindAction::NextTrack);
                            }

                            // Timestamp display
                            let time_txt = format!(
                                "{} / {}",
                                format_duration(pos_secs.max(0.0) as u64),
                                format_duration(dur_secs.max(0.0) as u64)
                            );
                            p.text(
                                pos2(screen.left() + 156.0, ctrl_y),
                                egui::Align2::LEFT_CENTER,
                                time_txt,
                                egui::FontId::proportional(13.0),
                                Color32::from_rgb(225, 225, 225),
                            );

                            // Right side: Exit Fullscreen button + Quality selector pill + Mute button
                            let exit_r = Rect::from_center_size(pos2(screen.right() - 36.0, ctrl_y), Vec2::splat(36.0));
                            let exit_resp = ui
                                .interact(exit_r, ui.id().with("fs_exit"), Sense::click())
                                .on_hover_text("Exit fullscreen (Esc / F)");
                            if exit_resp.hovered() {
                                p.circle_filled(exit_r.center(), 17.0, Color32::from_rgba_unmultiplied(255, 255, 255, 36));
                            }
                            paint_icon(p, exit_r.center(), 17.0, Icon::FullscreenExit, Color32::WHITE);
                            if exit_resp.clicked() {
                                intents.push(UiIntent::ToggleVideoFullscreen);
                            }

                            let badge_label = active_video_info
                                .as_ref()
                                .map(|i| i.badge.clone())
                                .unwrap_or_else(|| VideoQuality::short_badge(self.settings.video_quality.max_height()));
                            let q_r = Rect::from_center_size(pos2(exit_r.left() - 42.0, ctrl_y), Vec2::new(62.0, 28.0));
                            let q_resp = ui
                                .interact(q_r, ui.id().with("fs_qual"), Sense::click())
                                .on_hover_text("Video quality (up to 4K)");
                            p.rect_filled(
                                q_r,
                                CornerRadius::same(14),
                                if q_resp.hovered() || self.video_quality_menu_open {
                                    Color32::from_rgb(56, 56, 56)
                                } else {
                                    Color32::from_rgb(34, 34, 34)
                                },
                            );
                            p.rect_stroke(
                                q_r,
                                CornerRadius::same(14),
                                Stroke::new(1.0_f32, Color32::from_rgb(88, 88, 88)),
                                egui::StrokeKind::Inside,
                            );
                            p.text(
                                q_r.center(),
                                egui::Align2::CENTER_CENTER,
                                &badge_label,
                                egui::FontId::proportional(12.5),
                                Color32::WHITE,
                            );
                            if q_resp.clicked() {
                                self.video_quality_menu_open = !self.video_quality_menu_open;
                            }

                            let mute_r = Rect::from_center_size(pos2(q_r.left() - 30.0, ctrl_y), Vec2::splat(34.0));
                            let mute_resp = ui.interact(mute_r, ui.id().with("fs_mute"), Sense::click());
                            if mute_resp.hovered() {
                                p.circle_filled(mute_r.center(), 16.0, Color32::from_rgba_unmultiplied(255, 255, 255, 34));
                            }
                            let vol_icon = if self.settings.muted || self.settings.volume <= 0.001 {
                                Icon::VolumeMute
                            } else if self.settings.volume < 0.5 {
                                Icon::VolumeLow
                            } else {
                                Icon::VolumeHigh
                            };
                            paint_icon(p, mute_r.center(), 16.0, vol_icon, Color32::WHITE);
                            if mute_resp.clicked() {
                                bar_actions.push(KeybindAction::MuteToggle);
                            }

                            if self.video_quality_menu_open {
                                let menu_w = 172.0_f32;
                                let menu_x = (q_r.right() - menu_w).max(16.0);
                                let menu_y = (q_r.top() - 216.0).max(20.0);
                                let area = egui::Area::new(egui::Id::new("ytm_fs_quality_popup"))
                                    .order(egui::Order::Tooltip)
                                    .fixed_pos(pos2(menu_x, menu_y))
                                    .show(ctx, |ui| {
                                        Frame::new()
                                            .fill(Color32::from_rgb(24, 24, 24))
                                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(60, 60, 60)))
                                            .corner_radius(CornerRadius::same(10))
                                            .inner_margin(Margin::symmetric(6, 6))
                                            .show(ui, |ui| {
                                                ui.set_width(menu_w - 12.0);
                                                for q in [
                                                    VideoQuality::Auto,
                                                    VideoQuality::Uhd2160p,
                                                    VideoQuality::Qhd1440p,
                                                    VideoQuality::Fhd1080p,
                                                    VideoQuality::Hd720p,
                                                    VideoQuality::Sd480p,
                                                ] {
                                                    let avail = q == VideoQuality::Auto
                                                        || available_video_heights.is_empty()
                                                        || available_video_heights.iter().any(|&h| h >= q.max_height().saturating_sub(80));
                                                    if !avail {
                                                        continue;
                                                    }
                                                    let sel = self.settings.video_quality == q;
                                                    let row = ui.add(
                                                        egui::Button::new(
                                                            RichText::new(if sel {
                                                                format!("✓  {}", q.label())
                                                            } else {
                                                                format!("    {}", q.label())
                                                            })
                                                            .size(13.0)
                                                            .color(if sel { Color32::WHITE } else { TEXT_SECONDARY }),
                                                        )
                                                        .fill(Color32::TRANSPARENT)
                                                        .min_size(Vec2::new(menu_w - 16.0, 29.0)),
                                                    );
                                                    if row.clicked() {
                                                        self.video_quality_menu_open = false;
                                                        intents.push(UiIntent::SetVideoQuality(q));
                                                    }
                                                }
                                            });
                                    });
                                if ctx.input(|i| i.pointer.any_pressed()) {
                                    if let Some(pt) = ctx.input(|i| i.pointer.interact_pos()) {
                                        if !q_r.contains(pt) && !area.response.rect.contains(pt) {
                                            self.video_quality_menu_open = false;
                                        }
                                    }
                                }
                            }
                        }
                    });
                apply_hover_pointer_cursor(ctx);
                return;
            }

            // 1. Exact YouTube Music Desktop Top Header Bar (64px)
            let side_w_for_header = if self.sidebar_collapsed { 72.0 } else { 232.0 };
            egui::TopBottomPanel::top("ytm_top_bar")
                .exact_height(64.0)
                .frame(
                    Frame::new()
                        .fill(BG_CANVAS)
                        .stroke(Stroke::NONE)
                        .inner_margin(Margin::symmetric(16, 0)),
                )
                .show(ctx, |ui| {
                    let hr = ui.max_rect();
                    if let Some(ref bd) = header_backdrop {
                        // Flush from exact sidebar right edge to window right edge (zero gap, exact UV continuity!)
                        let bg_rect = Rect::from_min_max(
                            pos2(side_w_for_header, hr.top()),
                            pos2(hr.right() + 16.0, hr.bottom()),
                        );
                        paint_blurred_cover_backdrop(
                            ui.painter(),
                            bg_rect,
                            bd,
                            0.0,
                            64.0 / backdrop_total_h,
                        );
                    }
                    // Continuous 1px vertical sidebar divider line matching music.youtube.com
                    ui.painter().line_segment(
                        [
                            pos2(side_w_for_header, hr.top()),
                            pos2(side_w_for_header, hr.bottom()),
                        ],
                        Stroke::new(1.0_f32, Color32::from_rgb(28, 28, 28)),
                    );
                    ui.horizontal_centered(|ui| {
                        // Left: Hamburger menu toggle + official YouTube Music red disc logo + "Music"
                        if icon_button(
                            ui,
                            Icon::Menu,
                            18.0,
                            38.0,
                            TEXT_PRIMARY,
                            Color32::WHITE,
                            "Toggle sidebar",
                        )
                        .clicked()
                        {
                            self.sidebar_collapsed = !self.sidebar_collapsed;
                        }
                        ui.add_space(6.0);
                        let logo_clicked = draw_ytm_logo(ui, 26.0).clicked();
                        let word_clicked = ui
                            .add(
                                egui::Label::new(
                                    RichText::new("Music")
                                        .size(20.0)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                )
                                .sense(Sense::click()),
                            )
                            .clicked();
                        if logo_clicked || word_clicked {
                            self.player_overlay_open = false;
                            self.active_tab = NavTab::Home;
                        }

                        // Align search bar cleanly to the right of the sidebar rail just like desktop YTM
                        let target_search_x = side_w_for_header + 56.0;
                        let pad_to_search = (target_search_x - ui.cursor().left()).max(24.0);
                        ui.add_space(pad_to_search);

                        // Center-left: Persistent YTM rounded Search Bar (frosted glassy over blurred backdrop!)
                        let search_w = (ui.available_width() - 210.0).clamp(220.0, 460.0);
                        let (search_fill, search_stroke) = if header_backdrop.is_some() {
                            (
                                Color32::from_rgba_premultiplied(26, 26, 26, 26),
                                Color32::from_rgba_premultiplied(50, 50, 50, 50),
                            )
                        } else {
                            (BG_SEARCH, Color32::from_rgb(48, 48, 48))
                        };
                        let search_frame_resp = Frame::new()
                            .fill(search_fill)
                            .stroke(Stroke::new(1.0_f32, search_stroke))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(14, 7))
                            .show(ui, |ui| {
                                ui.set_width(search_w);
                                ui.horizontal(|ui| {
                                    let (srect, _) =
                                        ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                                    paint_icon(
                                        ui.painter(),
                                        srect.center(),
                                        15.0,
                                        Icon::Search,
                                        TEXT_SECONDARY,
                                    );
                                    ui.add_space(4.0);
                                    let resp = ui.add_sized(
                                        [(search_w - 48.0).max(120.0), 22.0],
                                        egui::TextEdit::singleline(&mut self.search_input)
                                            .frame(false)
                                            .hint_text("Search songs, albums, artists, podcasts"),
                                    );
                                    if self.focus_search_next {
                                        resp.request_focus();
                                        self.focus_search_next = false;
                                        self.search_dropdown_open = true;
                                    }
                                    if resp.gained_focus() {
                                        self.search_dropdown_open = true;
                                    }
                                    if resp.changed() {
                                        self.search_dropdown_open = true;
                                        let trimmed = self.search_input.trim().to_string();
                                        if trimmed.is_empty() {
                                            self.search_suggestions = Default::default();
                                            self.last_suggest_query.clear();
                                            self.pending_suggest = None;
                                            self.search_suggest_loading = false;
                                        } else if !self.settings.offline_mode {
                                            self.pending_suggest = Some((trimmed, Instant::now()));
                                        }
                                    }
                                    if resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                        && !self.search_input.trim().is_empty()
                                    {
                                        self.search_dropdown_open = false;
                                        intents.push(UiIntent::RunSearch {
                                            query: self.search_input.trim().to_string(),
                                            filter: self.search_filter,
                                        });
                                    }
                                    if !self.search_input.is_empty()
                                        && icon_button(
                                            ui,
                                            Icon::Close,
                                            11.0,
                                            20.0,
                                            TEXT_SECONDARY,
                                            Color32::WHITE,
                                            "Clear",
                                        )
                                        .clicked()
                                    {
                                        self.search_input.clear();
                                        self.search_suggestions = Default::default();
                                        self.last_suggest_query.clear();
                                        self.pending_suggest = None;
                                    }
                                });
                            });
                        search_bar_rect = Some(search_frame_resp.response.rect);

                        // Right: Offline toggle + Settings gear + Account avatar dropdown / "Sign in" white pill
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(ref acct) = self.settings.account_info {
                                let av = self.images.get_or_load(None, acct.avatar_url.as_deref());
                                let av_resp = draw_thumb(ui, av.as_ref(), Vec2::splat(30.0), 15, accent, false)
                                    .on_hover_text(&acct.name);
                                avatar_btn_rect = Some(av_resp.rect);
                                if av_resp.clicked() {
                                    self.account_menu_open = !self.account_menu_open;
                                }
                            } else if self.auth_busy {
                                skeleton_circle(ui, 30.0, 0.0);
                            } else if ytm_white_pill_btn(ui, "Sign in").clicked() {
                                intents.push(UiIntent::StartGoogleSignIn);
                            }

                            ui.add_space(6.0);
                            if icon_button(
                                ui,
                                Icon::Settings,
                                18.0,
                                36.0,
                                if self.active_tab == NavTab::Settings {
                                    Color32::WHITE
                                } else {
                                    TEXT_SECONDARY
                                },
                                Color32::WHITE,
                                "Settings",
                            )
                            .clicked()
                            {
                                self.player_overlay_open = false;
                                self.active_tab = NavTab::Settings;
                            }

                            let off = self.settings.offline_mode;
                            if icon_button(
                                ui,
                                Icon::Offline,
                                17.0,
                                36.0,
                                if off { GREEN_OFFLINE } else { TEXT_SECONDARY },
                                if off { GREEN_OFFLINE } else { Color32::WHITE },
                                if off { "Offline mode (click to go online)" } else { "Switch to offline mode" },
                            )
                            .clicked()
                            {
                                intents.push(UiIntent::ToggleOfflineMode(!off));
                            }
                        });
                    });
                });

            // 2. Exact YouTube Music Desktop Bottom Player Bar (72px, #212121 + flush top-edge red scrubber,
            //    with all controls & artwork geometrically centered symmetrically between the red bar and bottom edge!)
            egui::TopBottomPanel::bottom("ytm_player_bar")
                .exact_height(72.0)
                .frame(Frame::new().fill(BG_PLAYER).inner_margin(Margin::ZERO))
                .show(ctx, |ui| {
                    let panel_rect = ui.max_rect();
                    let content_rect = Rect::from_min_max(
                        pos2(panel_rect.left() + 16.0, panel_rect.top() + 2.5),
                        pos2(panel_rect.right() - 16.0, panel_rect.bottom()),
                    );
                    let content_h = content_rect.height();

                    // Top-edge scrubber interaction on an unclipped Foreground Area spanning
                    // `panel_rect.top() - 6 .. panel_rect.top() + 8` so both the full 13px red
                    // hover dot and click/drag hit zone are 100% unclipped above the gray bar!
                    let max_d = dur_secs.max(1.0);
                    let display_pos = self.seek_drag_value.unwrap_or(pos_secs);
                    let frac = (display_pos / max_d).clamp(0.0, 1.0) as f32;
                    let mut hovered_or_drag = false;
                    egui::Area::new(egui::Id::new("ytm_scrubber_hit_area"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(pos2(panel_rect.left(), panel_rect.top() - 6.0))
                        .show(ctx, |ui| {
                            let (scrub_hit, scrub_resp) = ui.allocate_exact_size(
                                Vec2::new(panel_rect.width(), 14.0),
                                Sense::click_and_drag(),
                            );
                            hovered_or_drag = scrub_resp.hovered() || scrub_resp.dragged();
                            if scrub_resp.dragged() || scrub_resp.clicked() {
                                if let Some(ptr) = scrub_resp.interact_pointer_pos() {
                                    let new_frac = ((ptr.x - scrub_hit.left())
                                        / scrub_hit.width().max(1.0))
                                    .clamp(0.0, 1.0);
                                    let target_sec = new_frac as f64 * max_d;
                                    if scrub_resp.dragged() {
                                        self.seek_drag_value = Some(target_sec);
                                    } else {
                                        self.seek_drag_value = None;
                                        seek_target_secs = Some(target_sec);
                                    }
                                }
                            }
                            if scrub_resp.drag_stopped() {
                                if let Some(sec) = self.seek_drag_value.take() {
                                    seek_target_secs = Some(sec);
                                }
                            }
                        });

                    // Main 3-section player controls strip symmetrically centered in `content_rect`!
                    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
                        ui.set_min_size(content_rect.size());
                        ui.horizontal_centered(|ui| {
                            let w = content_rect.width();
                            let left_w = 240.0_f32.min(w * 0.30);
                            let right_w = 250.0_f32.min(w * 0.32);
                            let center_w = (w - left_w - right_w).max(160.0);

                            // LEFT (exact YTM): Prev | Play/Pause | Next | elapsed / total
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, content_h),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    if icon_button(
                                        ui,
                                        Icon::Prev,
                                        16.0,
                                        36.0,
                                        TEXT_PRIMARY,
                                        Color32::WHITE,
                                        "Previous",
                                    )
                                    .clicked()
                                    {
                                        bar_actions.push(KeybindAction::PrevTrack);
                                    }

                                    let play_icon = if is_playing { Icon::Pause } else { Icon::Play };
                                    if icon_button(
                                        ui,
                                        play_icon,
                                        24.0,
                                        44.0,
                                        Color32::WHITE,
                                        Color32::WHITE,
                                        if is_playing { "Pause" } else { "Play" },
                                    )
                                    .clicked()
                                    {
                                        bar_actions.push(KeybindAction::PlayPause);
                                    }

                                    if icon_button(
                                        ui,
                                        Icon::Next,
                                        16.0,
                                        36.0,
                                        TEXT_PRIMARY,
                                        Color32::WHITE,
                                        "Next",
                                    )
                                    .clicked()
                                    {
                                        bar_actions.push(KeybindAction::NextTrack);
                                    }

                                    ui.add_space(8.0);
                                    if self.loading_track {
                                        skeleton_rect(ui, Vec2::new(66.0, 12.0), 6, 0.0);
                                    } else {
                                        ui.label(
                                            RichText::new(format!(
                                                "{} / {}",
                                                format_duration(display_pos as u64),
                                                format_duration(dur_secs as u64)
                                            ))
                                            .size(12.0)
                                            .color(TEXT_SECONDARY),
                                        );
                                    }
                                },
                            );

                            // CENTER (exact YTM): 44x44 Cover Art + Title & Artist + Like + Download
                            ui.allocate_ui_with_layout(
                                Vec2::new(center_w, content_h),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.set_min_size(Vec2::new(center_w, content_h));
                                    if let Some(ref track) = self.current_track.clone() {
                                        let content_w = center_w.min(460.0);
                                        let pad = ((center_w - content_w) * 0.5).max(0.0);
                                        ui.add_space(pad);

                                        let tex = self.images.get_or_load_row(
                                            track.local_thumb_path.as_deref(),
                                            track.thumbnail_url.as_deref(),
                                        );
                                        if draw_thumb(ui, tex.as_ref(), Vec2::splat(44.0), 8, accent, false)
                                            .on_hover_text("Toggle Now Playing")
                                            .clicked()
                                        {
                                            self.player_overlay_open = !self.player_overlay_open;
                                            if self.player_overlay_open {
                                                intents.push(UiIntent::RefreshLyrics);
                                            }
                                        }
                                        ui.add_space(10.0);

                                        let txt_w = (content_w - 184.0).max(80.0);
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(txt_w, 40.0),
                                            egui::Layout::top_down(egui::Align::LEFT),
                                            |ui| {
                                                ui.add_space(1.0);
                                                let t_resp = ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&track.title)
                                                            .size(14.0)
                                                            .strong()
                                                            .color(TEXT_PRIMARY),
                                                    )
                                                    .truncate()
                                                    .sense(Sense::click()),
                                                );
                                                if t_resp.clicked() {
                                                    self.player_overlay_open = !self.player_overlay_open;
                                                    if self.player_overlay_open {
                                                        intents.push(UiIntent::RefreshLyrics);
                                                    }
                                                }
                                                let mut sub = track.artist_display();
                                                if let Some(ref alb) = track.album {
                                                    if !alb.is_empty() {
                                                        sub.push_str(" • ");
                                                        sub.push_str(alb);
                                                    }
                                                }
                                                let sub_resp = ui.add(
                                                    egui::Label::new(
                                                        RichText::new(sub)
                                                            .size(12.5)
                                                            .color(TEXT_SECONDARY),
                                                    )
                                                    .truncate()
                                                    .sense(Sense::click()),
                                                );
                                                if sub_resp.clicked() {
                                                    if let Some(ref abid) = track.artist_browse_id {
                                                        intents.push(UiIntent::OpenBrowse {
                                                            browse_id: abid.clone(),
                                                        });
                                                    } else if let Some(ref albid) = track.album_browse_id {
                                                        intents.push(UiIntent::OpenBrowse {
                                                            browse_id: albid.clone(),
                                                        });
                                                    }
                                                }
                                            },
                                        );

                                        // Exact desktop music.youtube.com center controls: Like, Dislike, ⋮ Action menu (+ offline badge)
                                        let liked = track.is_liked.unwrap_or(false);
                                        if icon_button(
                                            ui,
                                            if liked { Icon::ThumbUpFilled } else { Icon::ThumbUp },
                                            15.5,
                                            30.0,
                                            if liked { Color32::WHITE } else { TEXT_SECONDARY },
                                            Color32::WHITE,
                                            if liked { "Remove like" } else { "Like" },
                                        )
                                        .clicked()
                                        {
                                            intents.push(UiIntent::ToggleLikeTrack(track.clone()));
                                        }

                                        let disliked = track.is_disliked.unwrap_or(false);
                                        if icon_button(
                                            ui,
                                            if disliked { Icon::ThumbDownFilled } else { Icon::ThumbDown },
                                            15.5,
                                            30.0,
                                            if disliked { Color32::WHITE } else { TEXT_SECONDARY },
                                            Color32::WHITE,
                                            if disliked { "Remove dislike" } else { "Dislike" },
                                        )
                                        .clicked()
                                        {
                                            intents.push(UiIntent::ToggleDislikeTrack(track.clone()));
                                        }

                                        let more_r = icon_button(
                                            ui,
                                            Icon::MoreVert,
                                            16.0,
                                            30.0,
                                            TEXT_SECONDARY,
                                            Color32::WHITE,
                                            "Action menu",
                                        );
                                        if more_r.clicked() {
                                            intents.push(UiIntent::OpenTrackMenu {
                                                track: track.clone(),
                                                anchor: more_r.rect.left_top(),
                                            });
                                        }

                                        if self.offline.is_downloaded(&track.video_id) {
                                            let (r, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                                            paint_icon(ui.painter(), r.center(), 13.0, Icon::Downloads, GREEN_OFFLINE);
                                        }
                                    }
                                },
                            );

                            // RIGHT (exact YTM): Volume Slider + Mute + Repeat + Shuffle + Up-Next Chevron
                            ui.allocate_ui_with_layout(
                                Vec2::new(right_w, content_h),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if icon_button(
                                        ui,
                                        if self.player_overlay_open {
                                            Icon::ChevronDown
                                        } else {
                                            Icon::ChevronUp
                                        },
                                        16.0,
                                        34.0,
                                        if self.player_overlay_open {
                                            Color32::WHITE
                                        } else {
                                            TEXT_SECONDARY
                                        },
                                        Color32::WHITE,
                                        "Up Next",
                                    )
                                    .clicked()
                                    {
                                        self.player_overlay_open = !self.player_overlay_open;
                                        if self.player_overlay_open {
                                            intents.push(UiIntent::RefreshLyrics);
                                        }
                                    }

                                    if icon_button(
                                        ui,
                                        Icon::Shuffle,
                                        16.0,
                                        32.0,
                                        if self.settings.shuffle {
                                            Color32::WHITE
                                        } else {
                                            TEXT_MUTED
                                        },
                                        Color32::WHITE,
                                        "Shuffle",
                                    )
                                    .clicked()
                                    {
                                        self.settings.shuffle = !self.settings.shuffle;
                                        intents.push(UiIntent::SettingsChanged);
                                    }

                                    let rep_icon = if self.settings.repeat_mode == RepeatMode::One {
                                        Icon::RepeatOne
                                    } else {
                                        Icon::Repeat
                                    };
                                    if icon_button(
                                        ui,
                                        rep_icon,
                                        16.0,
                                        32.0,
                                        if self.settings.repeat_mode != RepeatMode::Off {
                                            Color32::WHITE
                                        } else {
                                            TEXT_MUTED
                                        },
                                        Color32::WHITE,
                                        "Repeat",
                                    )
                                    .clicked()
                                    {
                                        self.settings.repeat_mode = self.settings.repeat_mode.cycle();
                                        intents.push(UiIntent::SettingsChanged);
                                    }

                                    let vol_icon = if self.settings.muted || self.settings.volume <= 0.01 {
                                        Icon::VolumeMute
                                    } else if self.settings.volume < 0.5 {
                                        Icon::VolumeLow
                                    } else {
                                        Icon::VolumeHigh
                                    };
                                    if icon_button(
                                        ui,
                                        vol_icon,
                                        16.0,
                                        32.0,
                                        TEXT_SECONDARY,
                                        Color32::WHITE,
                                        "Mute",
                                    )
                                    .clicked()
                                    {
                                        bar_actions.push(KeybindAction::MuteToggle);
                                    }

                                    let cur_vol = if self.settings.muted {
                                        0.0
                                    } else {
                                        self.settings.volume.clamp(0.0, 1.0)
                                    };
                                    let (srect, sresp) = ui.allocate_exact_size(
                                        Vec2::new(88.0, 24.0),
                                        egui::Sense::click_and_drag(),
                                    );
                                    let pad = 6.0_f32;
                                    let track_l = srect.left() + pad;
                                    let track_r = srect.right() - pad;
                                    let track_w = (track_r - track_l).max(1.0);
                                    let cy = srect.center().y;

                                    let mut new_vol: Option<f32> = None;
                                    if sresp.clicked() || sresp.dragged() {
                                        if let Some(pos) = sresp.interact_pointer_pos() {
                                            new_vol = Some(((pos.x - track_l) / track_w).clamp(0.0, 1.0));
                                        }
                                    } else if sresp.hovered() {
                                        let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
                                        if scroll_y.abs() > 0.5 {
                                            let step = if scroll_y > 0.0 { 0.05 } else { -0.05 };
                                            new_vol = Some((cur_vol + step).clamp(0.0, 1.0));
                                        }
                                    }

                                    let disp_vol = new_vol.unwrap_or(cur_vol);
                                    let knob_x = track_l + track_w * disp_vol;
                                    let track_h = 3.0_f32;
                                    let p = ui.painter();
                                    // Inactive track behind
                                    p.rect_filled(
                                        egui::Rect::from_min_max(
                                            egui::pos2(track_l, cy - track_h * 0.5),
                                            egui::pos2(track_r, cy + track_h * 0.5),
                                        ),
                                        CornerRadius::same(2),
                                        Color32::from_rgb(96, 96, 96),
                                    );
                                    // Active white fill strictly ending at the knob center (never past the circle!)
                                    if knob_x > track_l + 0.5 {
                                        p.rect_filled(
                                            egui::Rect::from_min_max(
                                                egui::pos2(track_l, cy - track_h * 0.5),
                                                egui::pos2(knob_x, cy + track_h * 0.5),
                                            ),
                                            CornerRadius::same(2),
                                            Color32::WHITE,
                                        );
                                    }
                                    // Crisp solid white YTM knob circle painted cleanly on top
                                    let knob_r = if sresp.hovered() || sresp.dragged() { 6.5 } else { 5.5 };
                                    p.circle_filled(egui::pos2(knob_x, cy), knob_r, Color32::WHITE);

                                    if let Some(v) = new_vol {
                                        self.settings.volume = v;
                                        self.settings.muted = v <= 0.001;
                                        self.audio.set_volume(self.settings.volume);
                                        self.audio.set_muted(self.settings.muted);
                                        intents.push(UiIntent::SettingsChanged);
                                    }
                                },
                            );
                        });
                    });

                    // Paint flush top-edge red progress bar & full UNCLIPPED hover scrubber circle
                    // on a foreground layer so the 12px red circle is NEVER sliced in half at the panel edge!
                    let bar_h: f32 = if hovered_or_drag { 4.0 } else { 2.5 };
                    let bar_y = panel_rect.top() - (bar_h * 0.5 - 1.25).max(0.0);
                    let p = ctx.layer_painter(egui::LayerId::new(
                        egui::Order::Foreground,
                        egui::Id::new("ytm_scrubber_overlay"),
                    ));
                    p.rect_filled(
                        Rect::from_min_size(pos2(panel_rect.left(), bar_y), vec2(panel_rect.width(), bar_h)),
                        CornerRadius::ZERO,
                        Color32::from_rgb(68, 68, 68),
                    );
                    let played_w = panel_rect.width() * frac;
                    if self.loading_track {
                        // Smooth traveling shimmer bar along the top edge while loading a track
                        let t = ctx.input(|i| i.time) as f32;
                        let seg_w = (panel_rect.width() * 0.24).max(120.0);
                        let travel = panel_rect.width() + seg_w;
                        let x0 = panel_rect.left() - seg_w + ((t * 420.0) % travel);
                        let x1 = (x0 + seg_w).min(panel_rect.right());
                        let x0_c = x0.max(panel_rect.left());
                        if x1 > x0_c {
                            p.rect_filled(
                                Rect::from_min_max(pos2(x0_c, bar_y), pos2(x1, bar_y + bar_h)),
                                CornerRadius::ZERO,
                                skeleton_shimmer_color(ctx, 0.0),
                            );
                        }
                    } else if played_w > 0.5 {
                        p.rect_filled(
                            Rect::from_min_size(pos2(panel_rect.left(), bar_y), vec2(played_w, bar_h)),
                            CornerRadius::ZERO,
                            accent,
                        );
                    }
                    if hovered_or_drag {
                        p.circle_filled(
                            pos2(panel_rect.left() + played_w, bar_y + bar_h * 0.5),
                            6.5,
                            accent,
                        );
                    }
                });

            // 3. Exact YouTube Music Desktop Left Navigation Sidebar (232px / 72px collapsed, #030303)
            let side_w = if self.sidebar_collapsed { 72.0 } else { 232.0 };
            egui::SidePanel::left("ytm_sidebar")
                .exact_width(side_w)
                .resizable(false)
                .frame(
                    Frame::new()
                        .fill(BG_SIDEBAR)
                        .stroke(Stroke::NONE)
                        .inner_margin(Margin::symmetric(8, 10)),
                )
                .show(ctx, |ui| {
                    let sr = ui.max_rect();
                    ui.painter().line_segment(
                        [
                            pos2(side_w, sr.top() - 10.0),
                            pos2(side_w, sr.bottom() + 10.0),
                        ],
                        Stroke::new(1.0_f32, Color32::from_rgb(28, 28, 28)),
                    );
                    let cur_tab = self.active_tab;
                    let overlay_open = self.player_overlay_open;
                    let nav_active = move |tab: NavTab| !overlay_open && cur_tab == tab;

                    if sidebar_nav_item(ui, Icon::Home, "Home", nav_active(NavTab::Home), self.sidebar_collapsed).clicked() {
                        self.player_overlay_open = false;
                        self.active_tab = NavTab::Home;
                    }
                    if sidebar_nav_item(ui, Icon::Explore, "Explore", nav_active(NavTab::Explore), self.sidebar_collapsed).clicked() {
                        self.player_overlay_open = false;
                        self.active_tab = NavTab::Explore;
                        if self.explore_category_title.is_some() {
                            intents.push(UiIntent::BackToExplore);
                        } else if self.explore_shelves.is_empty() && !self.explore_loading && !self.settings.offline_mode {
                            intents.push(UiIntent::RefreshExplore);
                        }
                    }
                    if sidebar_nav_item(ui, Icon::Library, "Library", nav_active(NavTab::Library), self.sidebar_collapsed).clicked() {
                        self.player_overlay_open = false;
                        self.active_tab = NavTab::Library;
                        self.library_subtab = LibrarySubTab::All;
                        if self.ytm.is_logged_in()
                            && self.library_data.landing_items.is_empty()
                            && self.library_data.playlists.is_empty()
                            && !self.library_loading
                        {
                            intents.push(UiIntent::RefreshLibrary);
                        }
                    }
                    if sidebar_nav_item(ui, Icon::Downloads, "Downloads", nav_active(NavTab::Downloads), self.sidebar_collapsed).clicked() {
                        self.player_overlay_open = false;
                        self.active_tab = NavTab::Downloads;
                    }

                    if !self.sidebar_collapsed {
                        ui.add_space(12.0);
                        ui.painter().line_segment(
                            [
                                pos2(ui.min_rect().left() + 8.0, ui.cursor().top()),
                                pos2(ui.min_rect().left() + side_w - 24.0, ui.cursor().top()),
                            ],
                            Stroke::new(1.0_f32, BORDER_SUBTLE),
                        );
                        ui.add_space(14.0);

                        // Authentic desktop music.youtube.com `+ New playlist` rounded pill button!
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            let np_btn = egui::Button::new(
                                RichText::new("+   New playlist")
                                    .size(13.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            )
                            .fill(Color32::from_rgb(33, 33, 33))
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(18))
                            .min_size(Vec2::new(side_w - 32.0, 36.0));
                            if ui.add(np_btn).clicked() {
                                intents.push(UiIntent::OpenCreatePlaylistModal);
                            }
                        });
                        ui.add_space(12.0);

                        egui::ScrollArea::vertical()
                            .id_salt("sidebar_playlists")
                            .drag_to_scroll(false)
                            .show(ui, |ui| {
                            let dl_tracks = self.offline.list_tracks();
                            let dl_count = dl_tracks.len();
                            let dl_pl_count = self.offline.list_playlists().len();
                            let dl_sub = if dl_pl_count > 0 {
                                format!(
                                    "{dl_pl_count} {} • {dl_count} songs",
                                    if dl_pl_count == 1 { "playlist" } else { "playlists" }
                                )
                            } else {
                                format!("{dl_count} songs")
                            };
                            let (dl_row, dl_play) = sidebar_playlist_item(
                                ui,
                                "Downloaded Music",
                                &dl_sub,
                                nav_active(NavTab::Downloads),
                            );
                            if dl_play && !dl_tracks.is_empty() {
                                intents.push(UiIntent::PlayList {
                                    tracks: dl_tracks,
                                    start_index: 0,
                                    shuffle: false,
                                });
                            } else if dl_row {
                                self.player_overlay_open = false;
                                self.active_tab = NavTab::Downloads;
                            }

                            if self.session_expired {
                                let (sr_click, _) = sidebar_playlist_item(
                                    ui,
                                    "Sign in again",
                                    "Session expired",
                                    false,
                                );
                                if sr_click {
                                    intents.push(UiIntent::StartGoogleSignIn);
                                }
                            } else if self.settings.account_info.is_some() {
                                let (lm_row, lm_play) = sidebar_playlist_item(
                                    ui,
                                    "Liked Music",
                                    "Auto playlist",
                                    nav_active(NavTab::Library) && self.library_subtab == LibrarySubTab::Liked,
                                );
                                if lm_play {
                                    if !self.library_data.liked_tracks.is_empty() {
                                        intents.push(UiIntent::PlayList {
                                            tracks: self.library_data.liked_tracks.clone(),
                                            start_index: 0,
                                            shuffle: false,
                                        });
                                    } else {
                                        intents.push(UiIntent::PlayBrowse {
                                            browse_id: "VLLM".to_string(),
                                            shuffle: false,
                                        });
                                    }
                                } else if lm_row {
                                    self.player_overlay_open = false;
                                    self.active_tab = NavTab::Library;
                                    self.library_subtab = LibrarySubTab::Liked;
                                    if self.library_data.liked_tracks.is_empty() && !self.library_loading {
                                        intents.push(UiIntent::RefreshLibrary);
                                    }
                                }

                                if self.library_loading && self.library_data.playlists.is_empty() {
                                    for i in 0..6 {
                                        let p = i as f32 * 0.16;
                                        ui.add_space(8.0);
                                        ui.horizontal(|ui| {
                                            ui.add_space(12.0);
                                            ui.vertical(|ui| {
                                                let w1 = 96.0 + ((i * 23) % 44) as f32;
                                                let w2 = 54.0 + ((i * 13) % 26) as f32;
                                                skeleton_rect(ui, Vec2::new(w1, 12.0), 5, p);
                                                ui.add_space(5.0);
                                                skeleton_rect(ui, Vec2::new(w2, 9.0), 4, p + 0.08);
                                            });
                                        });
                                        ui.add_space(6.0);
                                    }
                                }

                                // Show pinned playlists first in the sidebar (just like YTM "Pin to Listen again"!)
                                let mut ordered_pls: Vec<&crate::model::ShelfItem> =
                                    self.library_data.playlists.iter().collect();
                                ordered_pls.sort_by_key(|pl| {
                                    if let ShelfItemKind::Playlist { browse_id, .. } = &pl.kind {
                                        if self.settings.pinned_playlists.contains(browse_id) {
                                            0u8
                                        } else {
                                            1u8
                                        }
                                    } else {
                                        1u8
                                    }
                                });

                                for pl in ordered_pls {
                                    if let ShelfItemKind::Playlist { browse_id, .. } = &pl.kind {
                                        if browse_id == "VLLM"
                                            || browse_id == "LM"
                                            || pl.title.eq_ignore_ascii_case("Liked Music")
                                        {
                                            continue;
                                        }
                                        let is_open = nav_active(NavTab::Playlist)
                                            && self
                                                .playlist_detail
                                                .as_ref()
                                                .map(|d| &d.browse_id == browse_id)
                                                .unwrap_or(false);
                                        let clean_sub = pl
                                            .subtitle
                                            .split(" • ")
                                            .next()
                                            .unwrap_or(&pl.subtitle);
                                        let is_pinned =
                                            self.settings.pinned_playlists.contains(browse_id);
                                        let display_sub = if is_pinned {
                                            format!("Pinned • {clean_sub}")
                                        } else {
                                            clean_sub.to_string()
                                        };
                                        let (pl_row, pl_play) =
                                            sidebar_playlist_item(ui, &pl.title, &display_sub, is_open);
                                        if pl_play {
                                            intents.push(UiIntent::PlayBrowse {
                                                browse_id: browse_id.clone(),
                                                shuffle: false,
                                            });
                                        } else if pl_row {
                                            intents.push(UiIntent::OpenBrowse {
                                                browse_id: browse_id.clone(),
                                            });
                                        }
                                    }
                                }
                            }
                        });
                    }
                });

            // 4. Main Content Canvas (#030303)
            egui::CentralPanel::default()
                .frame(
                    Frame::new()
                        .fill(BG_CANVAS)
                        .inner_margin(Margin::symmetric(32, 20)),
                )
                .show(ctx, |ui| {
                    if let Some((ref msg, at)) = self.status_toast {
                        if at.elapsed() < Duration::from_secs(3) {
                            Frame::new()
                                .fill(BG_SURFACE)
                                .corner_radius(CornerRadius::same(14))
                                .inner_margin(Margin::symmetric(14, 7))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(msg).size(12.5).color(TEXT_PRIMARY));
                                });
                            ui.add_space(10.0);
                        }
                    }

                    let current_lyrics = self
                        .current_track
                        .as_ref()
                        .and_then(|t| self.lyrics_cache.get(&t.video_id))
                        .and_then(|opt| opt.as_ref());
                    let current_related = self
                        .current_track
                        .as_ref()
                        .and_then(|t| self.related_cache.get(&t.video_id))
                        .and_then(|opt| opt.as_ref());
                    let playback_pos_secs = self.audio.position_secs();
                    let mut vctx = ViewCtx {
                        settings: &mut self.settings,
                        offline: &self.offline,
                        images: &mut self.images,
                        current_track: self.current_track.as_ref(),
                        queue: &self.queue,
                        queue_index: self.queue_index,
                        hotkey_report: self.hotkeys.report(),
                        recording_keybind: self.recording_keybind,
                        discord_connected: self.discord.is_connected(),
                        session_expired: self.session_expired,
                        playlist_sort: &mut self.playlist_sort,
                        playlist_menu_open: &mut self.playlist_menu_open,
                        playlist_find_open: &mut self.playlist_find_open,
                        playlist_find_query: &mut self.playlist_find_query,
                        playlist_edit_open: &mut self.playlist_edit_open,
                        playlist_edit_tab: &mut self.playlist_edit_tab,
                        playlist_edit_title: &mut self.playlist_edit_title,
                        playlist_edit_desc: &mut self.playlist_edit_desc,
                        playlist_edit_privacy: &mut self.playlist_edit_privacy,
                        playlist_edit_voting: &mut self.playlist_edit_voting,
                        playlist_privacy_menu_open: &mut self.playlist_privacy_menu_open,
                        playlist_voting_menu_open: &mut self.playlist_voting_menu_open,
                        playlist_collab_enabled: &mut self.playlist_collab_enabled,
                        playlist_collab_allow_new: &mut self.playlist_collab_allow_new,
                        playlist_share_open: &mut self.playlist_share_open,
                        playlist_confirm_delete: &mut self.playlist_confirm_delete,
                        auth_busy: self.auth_busy,
                        auth_status_msg: self.auth_status_msg.as_ref(),
                        download_dir_draft: &mut self.download_dir_draft,
                        download_filter: &mut self.download_filter,
                        downloads_subtab: &mut self.downloads_subtab,
                        search_input: &mut self.search_input,
                        search_filter: &mut self.search_filter,
                        search_loading: self.search_loading,
                        search_results: self.search_results.as_ref(),
                        home_loading: self.home_loading,
                        home_loading_more: self.home_loading_more,
                        home_has_more: self.home_continuation.is_some(),
                        home_chips: &self.home_chips,
                        home_shelves: &self.home_shelves,
                        home_backdrop_url: self.home_backdrop_url.as_deref(),
                        home_error: self.home_error.as_deref(),
                        active_mood: &mut self.active_mood,
                        explore_loading: self.explore_loading,
                        explore_shelves: &self.explore_shelves,
                        explore_category_title: self.explore_category_title.as_deref(),
                        library_loading: self.library_loading,
                        library_data: &self.library_data,
                        library_subtab: &mut self.library_subtab,
                        library_sort: &mut self.library_sort,
                        library_sort_menu_open: &mut self.library_sort_menu_open,
                        playlist_loading: self.playlist_loading,
                        playlist_detail: self.playlist_detail.as_ref(),
                        artist_loading: self.artist_loading,
                        artist_detail: self.artist_detail.as_ref(),
                        artist_bio_expanded: &mut self.artist_bio_expanded,
                        settings_subtab: &mut self.settings_subtab,
                        player_overlay_tab: &mut self.player_overlay_tab,
                        lyrics_loading: self.lyrics_loading,
                        current_lyrics,
                        related_loading: self.related_loading,
                        current_related,
                        video_mode: self.video_mode,
                        video_loading: self.video_loading,
                        video_texture: self.video.current_texture(),
                        video_active_info: active_video_info.as_ref(),
                        video_available_heights: &available_video_heights,
                        video_quality_menu_open: &mut self.video_quality_menu_open,
                        is_playing,
                        queue_source_label: &self.queue_source_label,
                        playback_pos_secs,
                        backdrop_total_h,
                    };

                    if self.player_overlay_open {
                        render_player_overlay(ui, &mut vctx, &mut intents);
                    } else {
                        match self.active_tab {
                            NavTab::Home => render_home(ui, &mut vctx, &mut intents),
                            NavTab::Explore => render_explore(ui, &mut vctx, &mut intents),
                            NavTab::Search => render_search(ui, &mut vctx, &mut intents),
                            NavTab::Library => render_library(ui, &mut vctx, &mut intents),
                            NavTab::Downloads => render_downloads(ui, &mut vctx, &mut intents),
                            NavTab::Playlist => render_playlist(ui, &mut vctx, &mut intents),
                            NavTab::Artist => render_artist(ui, &mut vctx, &mut intents),
                            NavTab::Settings => render_settings(ui, &mut vctx, &mut intents),
                        }
                    }
                });

            // 5. Instant Search Suggestions Floating Dropdown (exact desktop music.youtube.com!)
            if self.search_dropdown_open {
                if let Some(sb_rect) = search_bar_rect {
                    let typed_lower = self.search_input.trim().to_ascii_lowercase();
                    let matching_recent: Vec<String> = self
                        .settings
                        .recent_searches
                        .iter()
                        .filter(|r| {
                            typed_lower.is_empty()
                                || r.to_ascii_lowercase().contains(&typed_lower)
                        })
                        .take(3)
                        .cloned()
                        .collect();

                    let live_queries: Vec<String> = if typed_lower.is_empty() {
                        Vec::new()
                    } else {
                        self.search_suggestions
                            .queries
                            .iter()
                            .filter(|q| !matching_recent.iter().any(|r| r.eq_ignore_ascii_case(q)))
                            .take(4)
                            .cloned()
                            .collect()
                    };

                    let live_items = if typed_lower.is_empty() {
                        Vec::new()
                    } else {
                        self.search_suggestions.items.iter().take(4).cloned().collect()
                    };

                    let suggest_busy = !typed_lower.is_empty()
                        && (self.search_suggest_loading || self.pending_suggest.is_some());
                    let has_any = !matching_recent.is_empty()
                        || !live_queries.is_empty()
                        || !live_items.is_empty()
                        || suggest_busy;

                    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.search_dropdown_open = false;
                    } else if has_any {
                        let drop_pos = pos2(sb_rect.left(), sb_rect.bottom() + 4.0);
                        let drop_w = sb_rect.width().max(320.0);
                        let area_resp = egui::Area::new(egui::Id::new("ytm_search_dropdown"))
                            .order(egui::Order::Foreground)
                            .fixed_pos(drop_pos)
                            .show(ctx, |ui| {
                                Frame::new()
                                    .fill(Color32::from_rgb(10, 10, 10))
                                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(44, 44, 44)))
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(Margin::symmetric(8, 8))
                                    .show(ui, |ui| {
                                        ui.set_width((drop_w - 16.0).max(280.0));

                                        if suggest_busy
                                            && matching_recent.is_empty()
                                            && live_queries.is_empty()
                                            && live_items.is_empty()
                                        {
                                            for i in 0..4 {
                                                let p = i as f32 * 0.16;
                                                ui.horizontal(|ui| {
                                                    ui.add_space(10.0);
                                                    skeleton_circle(ui, 16.0, p);
                                                    ui.add_space(10.0);
                                                    let w = 130.0 + ((i * 47) % 120) as f32;
                                                    skeleton_rect(ui, Vec2::new(w, 12.0), 5, p + 0.08);
                                                });
                                                ui.add_space(12.0);
                                            }
                                        }

                                        // Recent searches (with delete trash icon)
                                        for rec in &matching_recent {
                                            let row_rect = Rect::from_min_size(
                                                ui.cursor().min,
                                                vec2(ui.available_width(), 36.0),
                                            );
                                            let hovered = ui.rect_contains_pointer(row_rect);
                                            Frame::new()
                                                .fill(if hovered {
                                                    Color32::from_rgba_premultiplied(24, 24, 24, 24)
                                                } else {
                                                    Color32::TRANSPARENT
                                                })
                                                .corner_radius(CornerRadius::same(8))
                                                .inner_margin(Margin::symmetric(8, 5))
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        let (ir, _) = ui.allocate_exact_size(
                                                            Vec2::splat(20.0),
                                                            Sense::hover(),
                                                        );
                                                        paint_icon(
                                                            ui.painter(),
                                                            ir.center(),
                                                            14.0,
                                                            Icon::Refresh,
                                                            TEXT_SECONDARY,
                                                        );
                                                        ui.add_space(8.0);
                                                        let lbl_w = (ui.available_width() - 34.0).max(120.0);
                                                        let lbl_resp = ui
                                                            .allocate_ui_with_layout(
                                                                Vec2::new(lbl_w, 24.0),
                                                                egui::Layout::left_to_right(egui::Align::Center),
                                                                |ui| {
                                                                    ui.add(
                                                                        egui::Label::new(
                                                                            RichText::new(rec)
                                                                                .size(13.5)
                                                                                .color(TEXT_PRIMARY),
                                                                        )
                                                                        .truncate()
                                                                        .sense(Sense::click()),
                                                                    )
                                                                },
                                                            )
                                                            .inner;
                                                        if lbl_resp.clicked() {
                                                            self.search_input = rec.clone();
                                                            self.search_dropdown_open = false;
                                                            intents.push(UiIntent::RunSearch {
                                                                query: rec.clone(),
                                                                filter: self.search_filter,
                                                            });
                                                        }
                                                        ui.with_layout(
                                                            egui::Layout::right_to_left(egui::Align::Center),
                                                            |ui| {
                                                                if icon_button(
                                                                    ui,
                                                                    Icon::Trash,
                                                                    13.0,
                                                                    24.0,
                                                                    TEXT_MUTED,
                                                                    Color32::WHITE,
                                                                    "Remove from history",
                                                                )
                                                                .clicked()
                                                                {
                                                                    remove_recent_search = Some(rec.clone());
                                                                }
                                                            },
                                                        );
                                                    });
                                                });
                                        }

                                        // Live autocomplete queries (with magnifying glass icon)
                                        for q in &live_queries {
                                            let row_rect = Rect::from_min_size(
                                                ui.cursor().min,
                                                vec2(ui.available_width(), 36.0),
                                            );
                                            let hovered = ui.rect_contains_pointer(row_rect);
                                            let resp = Frame::new()
                                                .fill(if hovered {
                                                    Color32::from_rgba_premultiplied(24, 24, 24, 24)
                                                } else {
                                                    Color32::TRANSPARENT
                                                })
                                                .corner_radius(CornerRadius::same(8))
                                                .inner_margin(Margin::symmetric(8, 5))
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        let (ir, _) = ui.allocate_exact_size(
                                                            Vec2::splat(20.0),
                                                            Sense::hover(),
                                                        );
                                                        paint_icon(
                                                            ui.painter(),
                                                            ir.center(),
                                                            14.0,
                                                            Icon::Search,
                                                            TEXT_SECONDARY,
                                                        );
                                                        ui.add_space(8.0);
                                                        let lbl_w = (ui.available_width() - 8.0).max(120.0);
                                                        ui.allocate_ui_with_layout(
                                                            Vec2::new(lbl_w, 24.0),
                                                            egui::Layout::left_to_right(egui::Align::Center),
                                                            |ui| {
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        RichText::new(q)
                                                                            .size(13.5)
                                                                            .color(TEXT_PRIMARY),
                                                                    )
                                                                    .truncate()
                                                                    .sense(Sense::click()),
                                                                )
                                                            },
                                                        )
                                                        .inner
                                                    })
                                                    .inner
                                                });
                                            if resp.inner.clicked() {
                                                self.search_input = q.clone();
                                                self.search_dropdown_open = false;
                                                intents.push(UiIntent::RunSearch {
                                                    query: q.clone(),
                                                    filter: self.search_filter,
                                                });
                                            }
                                        }

                                        if !live_items.is_empty()
                                            && (!matching_recent.is_empty() || !live_queries.is_empty())
                                        {
                                            ui.add_space(4.0);
                                            ui.painter().line_segment(
                                                [
                                                    pos2(ui.min_rect().left() + 6.0, ui.cursor().top()),
                                                    pos2(ui.min_rect().right() - 6.0, ui.cursor().top()),
                                                ],
                                                Stroke::new(1.0_f32, Color32::from_rgb(36, 36, 36)),
                                            );
                                            ui.add_space(6.0);
                                        }

                                        // Instant rich Song / Video / Album / Playlist matches with cover art!
                                        for item in &live_items {
                                            let row_rect = Rect::from_min_size(
                                                ui.cursor().min,
                                                vec2(ui.available_width(), 54.0),
                                            );
                                            let hovered = ui.rect_contains_pointer(row_rect);
                                            let mut clicked = false;
                                            Frame::new()
                                                .fill(if hovered {
                                                    Color32::from_rgba_premultiplied(24, 24, 24, 24)
                                                } else {
                                                    Color32::TRANSPARENT
                                                })
                                                .corner_radius(CornerRadius::same(8))
                                                .inner_margin(Margin::symmetric(8, 5))
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        let tex = self.images.get_or_load_row(
                                                            None,
                                                            item.thumbnail_url.as_deref(),
                                                        );
                                                        if draw_thumb(
                                                            ui,
                                                            tex.as_ref(),
                                                            Vec2::splat(40.0),
                                                            6,
                                                            accent,
                                                            matches!(item.kind, ShelfItemKind::Track(_)),
                                                        )
                                                        .clicked()
                                                        {
                                                            clicked = true;
                                                        }
                                                        ui.add_space(8.0);
                                                        let tw = (ui.available_width() - 8.0).max(120.0);
                                                        ui.allocate_ui_with_layout(
                                                            Vec2::new(tw, 40.0),
                                                            egui::Layout::top_down(egui::Align::LEFT),
                                                            |ui| {
                                                                ui.add_space(2.0);
                                                                if ui
                                                                    .add(
                                                                        egui::Label::new(
                                                                            RichText::new(&item.title)
                                                                                .size(13.5)
                                                                                .strong()
                                                                                .color(TEXT_PRIMARY),
                                                                        )
                                                                        .truncate()
                                                                        .sense(Sense::click()),
                                                                    )
                                                                    .clicked()
                                                                {
                                                                    clicked = true;
                                                                }
                                                                if ui
                                                                    .add(
                                                                        egui::Label::new(
                                                                            RichText::new(&item.subtitle)
                                                                                .size(12.0)
                                                                                .color(TEXT_SECONDARY),
                                                                        )
                                                                        .truncate()
                                                                        .sense(Sense::click()),
                                                                    )
                                                                    .clicked()
                                                                {
                                                                    clicked = true;
                                                                }
                                                            },
                                                        );
                                                    });
                                                });

                                            if clicked {
                                                self.search_dropdown_open = false;
                                                match &item.kind {
                                                    ShelfItemKind::Track(t) => {
                                                        intents.push(UiIntent::PlayTrack {
                                                            track: t.clone(),
                                                            start_radio: true,
                                                        });
                                                    }
                                                    ShelfItemKind::Album { browse_id }
                                                    | ShelfItemKind::Playlist { browse_id, .. }
                                                    | ShelfItemKind::Artist { browse_id } => {
                                                        intents.push(UiIntent::OpenBrowse {
                                                            browse_id: browse_id.clone(),
                                                        });
                                                    }
                                                    ShelfItemKind::Category {
                                                        browse_id, params, ..
                                                    } => {
                                                        intents.push(UiIntent::OpenExploreCategory {
                                                            title: item.title.clone(),
                                                            browse_id: browse_id.clone(),
                                                            params: params.clone(),
                                                        });
                                                    }
                                                }
                                            }
                                        }
                                    });
                            });

                        // Close dropdown cleanly when user clicks anywhere outside the search bar & dropdown
                        if ctx.input(|i| i.pointer.any_pressed()) {
                            if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
                                if !sb_rect.contains(pos) && !area_resp.response.rect.contains(pos) {
                                    self.search_dropdown_open = false;
                                }
                            }
                        }
                    }
                }
            }

            // 6. Top-Right Account Avatar Dropdown Menu (exact desktop music.youtube.com!)
            if self.account_menu_open {
                if let Some(av_rect) = avatar_btn_rect {
                    let menu_w = 248.0_f32;
                    let screen = ctx.screen_rect();
                    let pos = pos2(
                        (av_rect.right() - menu_w).clamp(12.0, screen.right() - menu_w - 12.0),
                        av_rect.bottom() + 8.0,
                    );
                    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.account_menu_open = false;
                    } else {
                        let acct_clone = self.settings.account_info.clone();
                        let area_resp = egui::Area::new(egui::Id::new("ytm_account_dropdown"))
                            .order(egui::Order::Tooltip)
                            .fixed_pos(pos)
                            .show(ctx, |ui| {
                                Frame::new()
                                    .fill(Color32::from_rgb(33, 33, 33))
                                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(56, 56, 56)))
                                    .corner_radius(CornerRadius::same(12))
                                    .inner_margin(Margin::symmetric(8, 10))
                                    .show(ui, |ui| {
                                        ui.set_width(menu_w - 16.0);
                                        if let Some(ref acct) = acct_clone {
                                            ui.horizontal(|ui| {
                                                let av = self.images.get_or_load(None, acct.avatar_url.as_deref());
                                                draw_thumb(ui, av.as_ref(), Vec2::splat(40.0), 20, accent, false);
                                                ui.add_space(10.0);
                                                ui.vertical(|ui| {
                                                    ui.label(
                                                        RichText::new(&acct.name)
                                                            .size(14.5)
                                                            .strong()
                                                            .color(TEXT_PRIMARY),
                                                    );
                                                    if let Some(ref h) = acct.handle {
                                                        ui.label(
                                                            RichText::new(h)
                                                                .size(12.5)
                                                                .color(TEXT_SECONDARY),
                                                        );
                                                    }
                                                });
                                            });
                                            ui.add_space(10.0);
                                            ui.separator();
                                            ui.add_space(6.0);
                                        }
                                        for (icon, lbl, act_id) in [
                                            (Icon::Account, "Account", 4u8),
                                            (Icon::History, "History", 0u8),
                                            (Icon::Downloads, "Downloads", 1u8),
                                            (Icon::Settings, "Settings", 2u8),
                                            (Icon::Close, "Sign out", 3u8),
                                        ] {
                                            let (r, resp) = ui.allocate_exact_size(
                                                Vec2::new(menu_w - 16.0, 38.0),
                                                Sense::click(),
                                            );
                                            if resp.hovered() {
                                                ui.painter().rect_filled(
                                                    r,
                                                    CornerRadius::same(6),
                                                    Color32::from_rgb(48, 48, 48),
                                                );
                                            }
                                            paint_icon(
                                                ui.painter(),
                                                pos2(r.left() + 18.0, r.center().y),
                                                16.0,
                                                icon,
                                                TEXT_PRIMARY,
                                            );
                                            ui.painter().text(
                                                pos2(r.left() + 44.0, r.center().y),
                                                egui::Align2::LEFT_CENTER,
                                                lbl,
                                                egui::FontId::proportional(14.0),
                                                TEXT_PRIMARY,
                                            );
                                            if resp.clicked() {
                                                self.account_menu_open = false;
                                                match act_id {
                                                    0 => {
                                                        self.player_overlay_open = false;
                                                        self.active_tab = NavTab::Library;
                                                        self.library_subtab = LibrarySubTab::History;
                                                    }
                                                    1 => intents.push(UiIntent::GoToTab(NavTab::Downloads)),
                                                    2 => intents.push(UiIntent::GoToTab(NavTab::Settings)),
                                                    4 => intents.push(UiIntent::GoToSettingsSubTab(SettingsSubTab::Account)),
                                                    _ => intents.push(UiIntent::SignOut),
                                                }
                                            }
                                        }
                                    });
                            });
                        if ctx.input(|i| i.pointer.any_pressed()) {
                            if let Some(p) = ctx.input(|i| i.pointer.interact_pos()) {
                                if !av_rect.contains(p) && !area_resp.response.rect.contains(p) {
                                    self.account_menu_open = false;
                                }
                            }
                        }
                    }
                }
            }

            // 7. Universal Floating Track `⋮` Context Menu (matches desktop music.youtube.com!)
            if let Some((menu_track, anchor)) = self.track_menu.clone() {
                if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.track_menu = None;
                } else {
                    let screen = ctx.screen_rect();
                    let menu_w = 240.0_f32;
                    let is_dl = self.offline.is_downloaded(&menu_track.video_id);
                    let is_liked = menu_track.is_liked.unwrap_or(false);
                    let has_album = menu_track.album_browse_id.is_some();
                    let has_artist = menu_track.artist_browse_id.is_some();
                    let row_count = 7 + usize::from(has_album) + usize::from(has_artist);
                    let menu_h = (row_count as f32) * 38.0 + 16.0;
                    let x = (anchor.x - menu_w + 28.0).clamp(12.0, (screen.right() - menu_w - 12.0).max(12.0));
                    let y = if anchor.y + menu_h + 12.0 > screen.bottom() {
                        (anchor.y - menu_h - 6.0).max(12.0)
                    } else {
                        anchor.y + 4.0
                    };

                    let area_resp = egui::Area::new(egui::Id::new("ytm_track_context_menu"))
                        .order(egui::Order::Tooltip)
                        .fixed_pos(pos2(x, y))
                        .show(ctx, |ui| {
                            Frame::new()
                                .fill(Color32::from_rgb(33, 33, 33))
                                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(56, 56, 56)))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(6, 8))
                                .show(ui, |ui| {
                                    ui.set_width(menu_w - 12.0);
                                    let menu_row = |ui: &mut egui::Ui, icon: Icon, label: &str| -> bool {
                                        let (r, resp) = ui.allocate_exact_size(
                                            Vec2::new(menu_w - 12.0, 38.0),
                                            Sense::click(),
                                        );
                                        if resp.hovered() {
                                            ui.painter().rect_filled(
                                                r,
                                                CornerRadius::same(6),
                                                Color32::from_rgb(48, 48, 48),
                                            );
                                        }
                                        paint_icon(
                                            ui.painter(),
                                            pos2(r.left() + 18.0, r.center().y),
                                            16.0,
                                            icon,
                                            TEXT_PRIMARY,
                                        );
                                        ui.painter().text(
                                            pos2(r.left() + 44.0, r.center().y),
                                            egui::Align2::LEFT_CENTER,
                                            label,
                                            egui::FontId::proportional(13.5),
                                            TEXT_PRIMARY,
                                        );
                                        resp.clicked()
                                    };

                                    if menu_row(ui, Icon::Radio, "Start mix") {
                                        self.track_menu = None;
                                        intents.push(UiIntent::StartTrackMix(menu_track.clone()));
                                    }
                                    if menu_row(ui, Icon::PlayNext, "Play next") {
                                        self.track_menu = None;
                                        intents.push(UiIntent::PlayNextTrack(menu_track.clone()));
                                    }
                                    if menu_row(ui, Icon::QueueAdd, "Add to queue") {
                                        self.track_menu = None;
                                        intents.push(UiIntent::AddToQueue(menu_track.clone()));
                                    }
                                    if menu_row(
                                        ui,
                                        if is_liked { Icon::ThumbUpFilled } else { Icon::ThumbUp },
                                        if is_liked { "Remove from liked songs" } else { "Add to liked songs" },
                                    ) {
                                        self.track_menu = None;
                                        intents.push(UiIntent::ToggleLikeTrack(menu_track.clone()));
                                    }
                                    if menu_row(
                                        ui,
                                        if is_dl { Icon::Trash } else { Icon::Downloads },
                                        if is_dl { "Remove download" } else { "Download" },
                                    ) {
                                        self.track_menu = None;
                                        if is_dl {
                                            intents.push(UiIntent::DeleteOffline(menu_track.video_id.clone()));
                                        } else {
                                            intents.push(UiIntent::DownloadTrack(menu_track.clone()));
                                        }
                                    }
                                    if menu_row(ui, Icon::PlaylistAdd, "Save to playlist") {
                                        self.track_menu = None;
                                        intents.push(UiIntent::OpenSaveToPlaylist(vec![menu_track.clone()]));
                                    }
                                    if let Some(ref albid) = menu_track.album_browse_id {
                                        if menu_row(ui, Icon::Album, "Go to album") {
                                            self.track_menu = None;
                                            intents.push(UiIntent::OpenBrowse {
                                                browse_id: albid.clone(),
                                            });
                                        }
                                    }
                                    if let Some(ref abid) = menu_track.artist_browse_id {
                                        if menu_row(ui, Icon::Artist, "Go to artist") {
                                            self.track_menu = None;
                                            intents.push(UiIntent::OpenBrowse {
                                                browse_id: abid.clone(),
                                            });
                                        }
                                    }
                                    if menu_row(ui, Icon::Share, "Share") {
                                        self.track_menu = None;
                                        intents.push(UiIntent::ShareTrack(menu_track.clone()));
                                    }
                                });
                        });

                    if ctx.input(|i| i.pointer.any_pressed()) {
                        if let Some(p) = ctx.input(|i| i.pointer.interact_pos()) {
                            if !area_resp.response.rect.contains(p) {
                                self.track_menu = None;
                            }
                        }
                    }
                }
            }

            // 8. "Save to playlist" Modal (exact desktop music.youtube.com playlist picker!)
            if let Some(pending_tracks) = self.save_to_playlist_tracks.clone() {
                if !self.create_playlist_open {
                    let screen = ctx.screen_rect();
                    let scrim = ctx.layer_painter(egui::LayerId::new(
                        egui::Order::Foreground,
                        egui::Id::new("ytm_save_pl_scrim"),
                    ));
                    scrim.rect_filled(screen, CornerRadius::ZERO, Color32::from_rgba_premultiplied(0, 0, 0, 155));

                    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.save_to_playlist_tracks = None;
                    } else {
                        let modal_w = 380.0_f32.min(screen.width() - 40.0);
                        let area_resp = egui::Area::new(egui::Id::new("ytm_save_to_playlist_modal"))
                            .order(egui::Order::Tooltip)
                            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                            .show(ctx, |ui| {
                                Frame::new()
                                    .fill(Color32::from_rgb(33, 33, 33))
                                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(56, 56, 56)))
                                    .corner_radius(CornerRadius::same(12))
                                    .inner_margin(Margin::symmetric(20, 18))
                                    .show(ui, |ui| {
                                        ui.set_width(modal_w - 40.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new("Save to playlist")
                                                    .size(18.0)
                                                    .strong()
                                                    .color(TEXT_PRIMARY),
                                            );
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                if icon_button(ui, Icon::Close, 14.0, 28.0, TEXT_SECONDARY, Color32::WHITE, "Close").clicked() {
                                                    self.save_to_playlist_tracks = None;
                                                }
                                            });
                                        });
                                        ui.add_space(12.0);
                                        ui.separator();
                                        ui.add_space(8.0);

                                        egui::ScrollArea::vertical()
                                            .id_salt("save_pl_list")
                                            .max_height(300.0)
                                            .show(ui, |ui| {
                                                for pl in &self.library_data.playlists {
                                                    if let ShelfItemKind::Playlist { browse_id, .. } = &pl.kind {
                                                        if browse_id == "VLLM" || browse_id == "LM" || pl.title.eq_ignore_ascii_case("Liked Music") {
                                                            continue;
                                                        }
                                                        let (r, resp) = ui.allocate_exact_size(
                                                            Vec2::new(modal_w - 44.0, 52.0),
                                                            Sense::click(),
                                                        );
                                                        if resp.hovered() {
                                                            ui.painter().rect_filled(
                                                                r,
                                                                CornerRadius::same(8),
                                                                Color32::from_rgb(48, 48, 48),
                                                            );
                                                        }
                                                        let thumb_r = Rect::from_min_size(
                                                            pos2(r.left() + 6.0, r.top() + 6.0),
                                                            Vec2::splat(40.0),
                                                        );
                                                        if let Some(tex) = self.images.get_or_load_row(None, pl.thumbnail_url.as_deref()) {
                                                            ui.painter().image(
                                                                tex.id(),
                                                                thumb_r,
                                                                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                                                Color32::WHITE,
                                                            );
                                                        } else {
                                                            ui.painter().rect_filled(thumb_r, CornerRadius::same(6), Color32::from_rgb(44, 44, 44));
                                                        }
                                                        ui.painter().text(
                                                            pos2(r.left() + 56.0, r.top() + 18.0),
                                                            egui::Align2::LEFT_CENTER,
                                                            &pl.title,
                                                            egui::FontId::proportional(14.0),
                                                            TEXT_PRIMARY,
                                                        );
                                                        ui.painter().text(
                                                            pos2(r.left() + 56.0, r.top() + 36.0),
                                                            egui::Align2::LEFT_CENTER,
                                                            &pl.subtitle,
                                                            egui::FontId::proportional(12.0),
                                                            TEXT_SECONDARY,
                                                        );
                                                        if resp.clicked() {
                                                            intents.push(UiIntent::AddTracksToPlaylist {
                                                                browse_id: browse_id.clone(),
                                                                playlist_title: pl.title.clone(),
                                                                tracks: pending_tracks.clone(),
                                                            });
                                                            self.save_to_playlist_tracks = None;
                                                        }
                                                    }
                                                }
                                            });

                                        ui.add_space(12.0);
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if ytm_white_pill_btn(ui, "+  New playlist").clicked() {
                                                intents.push(UiIntent::OpenCreatePlaylistModal);
                                            }
                                        });
                                    });
                            });

                        if ctx.input(|i| i.pointer.any_pressed()) {
                            if let Some(p) = ctx.input(|i| i.pointer.interact_pos()) {
                                if !area_resp.response.rect.contains(p) {
                                    self.save_to_playlist_tracks = None;
                                }
                            }
                        }
                    }
                }
            }

            // 9. "New playlist" Modal (exact desktop music.youtube.com Create Playlist dialog!)
            if self.create_playlist_open {
                let screen = ctx.screen_rect();
                let scrim = ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::new("ytm_create_pl_scrim"),
                ));
                scrim.rect_filled(screen, CornerRadius::ZERO, Color32::from_rgba_premultiplied(0, 0, 0, 155));

                if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.create_playlist_open = false;
                } else {
                    let modal_w = 480.0_f32.min(screen.width() - 40.0);
                    let area_resp = egui::Area::new(egui::Id::new("ytm_create_playlist_modal"))
                        .order(egui::Order::Tooltip)
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .show(ctx, |ui| {
                            Frame::new()
                                .fill(Color32::from_rgb(33, 33, 33))
                                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(56, 56, 56)))
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(Margin::symmetric(24, 22))
                                .show(ui, |ui| {
                                    ui.set_width(modal_w - 48.0);
                                    ui.label(
                                        RichText::new("New playlist")
                                            .size(22.0)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                    ui.add_space(18.0);

                                    let field_w = modal_w - 48.0;
                                    ui.label(RichText::new("Title").size(12.0).color(TEXT_SECONDARY));
                                    ui.add_space(2.0);
                                    let t_resp = ui.add_sized(
                                        [field_w, 26.0],
                                        egui::TextEdit::singleline(&mut self.create_playlist_title)
                                            .frame(false)
                                            .text_color(TEXT_PRIMARY),
                                    );
                                    ui.painter().line_segment(
                                        [
                                            pos2(t_resp.rect.left(), t_resp.rect.bottom() + 2.0),
                                            pos2(t_resp.rect.right(), t_resp.rect.bottom() + 2.0),
                                        ],
                                        Stroke::new(
                                            if t_resp.has_focus() { 1.8_f32 } else { 1.0_f32 },
                                            if t_resp.has_focus() {
                                                Color32::from_rgb(62, 166, 255)
                                            } else {
                                                Color32::from_rgb(90, 90, 90)
                                            },
                                        ),
                                    );
                                    ui.add_space(20.0);

                                    ui.label(RichText::new("Description").size(12.0).color(TEXT_SECONDARY));
                                    ui.add_space(2.0);
                                    let d_resp = ui.add_sized(
                                        [field_w, 26.0],
                                        egui::TextEdit::singleline(&mut self.create_playlist_desc)
                                            .frame(false)
                                            .text_color(TEXT_PRIMARY),
                                    );
                                    ui.painter().line_segment(
                                        [
                                            pos2(d_resp.rect.left(), d_resp.rect.bottom() + 2.0),
                                            pos2(d_resp.rect.right(), d_resp.rect.bottom() + 2.0),
                                        ],
                                        Stroke::new(
                                            if d_resp.has_focus() { 1.8_f32 } else { 1.0_f32 },
                                            if d_resp.has_focus() {
                                                Color32::from_rgb(62, 166, 255)
                                            } else {
                                                Color32::from_rgb(90, 90, 90)
                                            },
                                        ),
                                    );
                                    ui.add_space(20.0);

                                    ui.label(RichText::new("Privacy").size(12.0).color(TEXT_SECONDARY));
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        for opt in ["Public", "Unlisted", "Private"] {
                                            let sel = self.create_playlist_privacy == opt;
                                            let btn = egui::Button::new(
                                                RichText::new(opt)
                                                    .size(13.0)
                                                    .color(if sel { Color32::BLACK } else { TEXT_PRIMARY }),
                                            )
                                            .fill(if sel {
                                                Color32::WHITE
                                            } else {
                                                Color32::from_rgb(44, 44, 44)
                                            })
                                            .corner_radius(CornerRadius::same(8))
                                            .min_size(Vec2::new(82.0, 32.0));
                                            if ui.add(btn).clicked() {
                                                self.create_playlist_privacy = opt.to_string();
                                            }
                                        }
                                    });
                                    ui.add_space(24.0);

                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        let can_create = !self.create_playlist_title.trim().is_empty();
                                        if ui
                                            .add_enabled(
                                                can_create,
                                                egui::Button::new(
                                                    RichText::new("Create")
                                                        .size(13.5)
                                                        .strong()
                                                        .color(Color32::BLACK),
                                                )
                                                .fill(Color32::WHITE)
                                                .corner_radius(CornerRadius::same(18))
                                                .min_size(Vec2::new(88.0, 34.0)),
                                            )
                                            .clicked()
                                        {
                                            intents.push(UiIntent::CreatePlaylist {
                                                title: self.create_playlist_title.trim().to_string(),
                                                description: self.create_playlist_desc.trim().to_string(),
                                                privacy: self.create_playlist_privacy.clone(),
                                            });
                                            self.create_playlist_open = false;
                                        }
                                        ui.add_space(8.0);
                                        let cancel_btn = egui::Button::new(
                                            RichText::new("Cancel").size(13.5).strong().color(TEXT_PRIMARY),
                                        )
                                        .fill(Color32::TRANSPARENT)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(18))
                                        .min_size(Vec2::new(72.0, 34.0));
                                        if ui.add(cancel_btn).clicked() {
                                            self.create_playlist_open = false;
                                        }
                                    });
                                });
                        });

                    if ctx.input(|i| i.pointer.any_pressed()) {
                        if let Some(p) = ctx.input(|i| i.pointer.interact_pos()) {
                            if !area_resp.response.rect.contains(p) {
                                self.create_playlist_open = false;
                            }
                        }
                    }
                }
            }

            // Automatically switch OS cursor to PointingHand over ANY clickable widget
            apply_hover_pointer_cursor(ctx);
        });

        if let Some(rem) = remove_recent_search {
            self.settings
                .recent_searches
                .retain(|q| !q.eq_ignore_ascii_case(&rem));
            self.save_settings();
            self.needs_repaint = true;
        }

        if let Some(target_sec) = seek_target_secs {
            self.seek_or_restart_at(target_sec);
        }

        if let Some(ew) = self.egui_winit.as_mut() {
            ew.handle_platform_output(&win, full_output.platform_output);
        }

        self.next_egui_repaint = full_output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .and_then(|vp| {
                if vp.repaint_delay == Duration::MAX {
                    None
                } else {
                    Some(Instant::now() + vp.repaint_delay.min(Duration::from_secs(2)))
                }
            });

        self.rasterizer.apply_textures_delta(&full_output.textures_delta);
        let primitives = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);

        if let (Some(surface), Some(nz_w), Some(nz_h)) = (
            self.surface.as_mut(),
            NonZeroU32::new(size.width),
            NonZeroU32::new(size.height),
        ) {
            if self.last_surface_size != (size.width, size.height) {
                let _ = surface.resize(nz_w, nz_h);
                self.last_surface_size = (size.width, size.height);
            }
            if let Ok(mut buffer) = surface.buffer_mut() {
                self.rasterizer.paint(
                    &mut buffer,
                    size.width as usize,
                    size.height as usize,
                    full_output.pixels_per_point,
                    BG_CANVAS,
                    &primitives,
                );
                let _ = buffer.present();
            }
        }

        self.images.end_frame();
        self.rasterizer.free_textures(&full_output.textures_delta);
        self.last_render = Instant::now();
        self.needs_repaint = false;

        for act in bar_actions {
            self.execute_keybind_action(act);
        }
        if !intents.is_empty() {
            self.process_intents(intents);
        }
    }
}

impl ApplicationHandler for YtmApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        // Clamp initial window size cleanly to the active monitor's logical work area so
        // the bottom player bar and top-right controls never open off-screen at any DPI.
        let (max_w, max_h) = event_loop
            .primary_monitor()
            .map(|m| {
                let sf = m.scale_factor();
                let s = m.size();
                (
                    ((s.width as f64 / sf) * 0.88).round() as u32,
                    ((s.height as f64 / sf) * 0.84).round() as u32,
                )
            })
            .unwrap_or((1280, 780));

        let init_w = self.settings.window_width.clamp(840, max_w.max(840));
        let init_h = self.settings.window_height.clamp(540, max_h.max(540));

        let mut attrs = WindowAttributes::default()
            .with_title("YouTube Music")
            .with_inner_size(LogicalSize::new(init_w, init_h))
            .with_maximized(self.settings.window_maximized)
            .with_min_inner_size(LogicalSize::new(780, 500));
        if let Some(icon) = build_ytm_window_icon() {
            attrs = attrs.with_window_icon(Some(icon));
        }

        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("Failed creating main window"),
        );

        apply_win32_dark_window_chrome(&window);

        let sb_ctx = softbuffer::Context::new(window.clone())
            .expect("Failed creating softbuffer context");
        let surface = softbuffer::Surface::new(&sb_ctx, window.clone())
            .expect("Failed creating softbuffer surface");

        let egui_winit = egui_winit::State::new(
            self.egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );

        // Query exact monitor refresh rate (e.g., 60 / 120 / 144 / 165 / 240 Hz) for smooth display-FPS scrolling!
        if let Some(mhz) = window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz())
        {
            if mhz >= 30_000 {
                let micros = (1_000_000_000u64 / mhz as u64).clamp(4_000, 16_667);
                self.display_frame_interval = Duration::from_micros(micros);
            }
        }

        self.window = Some(window.clone());
        self.surface = Some(surface);
        self.egui_winit = Some(egui_winit);
        self.needs_repaint = true;
        window.request_redraw();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        if let WindowEvent::ModifiersChanged(m) = &event {
            self.modifiers = m.state();
        }

        if let Some(recording_act) = self.recording_keybind {
            if let WindowEvent::KeyboardInput { event: key_ev, .. } = &event {
                if key_ev.state == ElementState::Pressed {
                    if let PhysicalKey::Code(code) = key_ev.physical_key {
                        if code == KeyCode::Escape {
                            self.recording_keybind = None;
                            self.needs_repaint = true;
                            return;
                        }
                        if let Some(combo) = winit_key_to_combo(
                            code,
                            self.modifiers.control_key(),
                            self.modifiers.alt_key(),
                            self.modifiers.shift_key(),
                            self.modifiers.super_key(),
                        ) {
                            let label = combo.display();
                            self.settings.keybinds.insert(
                                recording_act,
                                crate::config::KeybindEntry {
                                    enabled: true,
                                    combo: Some(combo),
                                },
                            );
                            self.recording_keybind = None;
                            self.hotkeys.apply(
                                self.settings.global_keybinds_enabled,
                                &self.settings.keybinds,
                            );
                            self.save_settings();
                            self.show_toast(format!(
                                "Bound {} to {}",
                                recording_act.label(),
                                label
                            ));
                            return;
                        }
                    }
                }
            }
        }

        let is_scroll_or_motion = matches!(
            event,
            WindowEvent::MouseWheel { .. }
                | WindowEvent::CursorMoved { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::KeyboardInput { .. }
        );
        if is_scroll_or_motion {
            self.last_interaction = Instant::now();
        }

        let consumed = if let (Some(win), Some(ew)) = (self.window.as_ref(), self.egui_winit.as_mut()) {
            let resp = ew.on_window_event(win, &event);
            if resp.repaint || matches!(event, WindowEvent::CursorMoved { .. }) {
                self.needs_repaint = true;
                // Trigger immediate redraw on wheel scroll / interaction paced to display Hz
                if matches!(event, WindowEvent::MouseWheel { .. })
                    && self.last_render.elapsed() >= self.display_frame_interval
                {
                    win.request_redraw();
                }
            }
            resp.consumed
        } else {
            false
        };

        match event {
            WindowEvent::CloseRequested => {
                self.save_settings();
                if self.settings.minimize_to_tray {
                    if let Some(ref win) = self.window {
                        win.set_visible(false);
                        self.window_visible = false;
                    }
                } else {
                    event_loop.exit();
                }
            }
            WindowEvent::Focused(f) => {
                self.window_focused = f;
                self.needs_repaint = true;
            }
            WindowEvent::Resized(new_size) => {
                if new_size.width > 0 && new_size.height > 0 {
                    if let Some(ref w) = self.window {
                        let is_max = w.is_maximized();
                        self.settings.window_maximized = is_max;
                        if !is_max {
                            let scale = w.scale_factor();
                            self.settings.window_width =
                                (new_size.width as f64 / scale).round() as u32;
                            self.settings.window_height =
                                (new_size.height as f64 / scale).round() as u32;
                        }
                    }
                }
                self.needs_repaint = true;
            }
            WindowEvent::CursorMoved { .. } => {
                if self.video_fullscreen {
                    self.video_last_pointer_move = Instant::now();
                    self.needs_repaint = true;
                }
            }
            WindowEvent::KeyboardInput { event: key_ev, .. }
                if !consumed && key_ev.state == ElementState::Pressed =>
            {
                if !self.egui_ctx.wants_keyboard_input() {
                    if let PhysicalKey::Code(code) = key_ev.physical_key {
                        match code {
                            KeyCode::Space => self.toggle_play_pause(),
                            KeyCode::ArrowRight if self.modifiers.control_key() => self.play_next(),
                            KeyCode::ArrowLeft if self.modifiers.control_key() => self.play_prev(),
                            KeyCode::KeyF if self.modifiers.control_key() => {
                                self.focus_search_next = true;
                                self.needs_repaint = true;
                            }
                            KeyCode::KeyF if self.player_overlay_open && self.video_mode => {
                                let next = !self.video_fullscreen;
                                self.set_video_fullscreen(next);
                            }
                            KeyCode::Slash => {
                                self.focus_search_next = true;
                                self.needs_repaint = true;
                            }
                            KeyCode::KeyM => self.toggle_mute(),
                            KeyCode::Escape if self.video_fullscreen => {
                                self.set_video_fullscreen(false);
                            }
                            KeyCode::Escape if self.player_overlay_open => {
                                self.player_overlay_open = false;
                                self.needs_repaint = true;
                            }
                            KeyCode::MediaPlayPause => self.toggle_play_pause(),
                            KeyCode::MediaTrackNext => self.play_next(),
                            KeyCode::MediaTrackPrevious => self.play_prev(),
                            KeyCode::MediaStop => {
                                self.audio.stop();
                                self.popup.hide();
                                self.needs_repaint = true;
                            }
                            _ => {}
                        }
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                if self.window_visible {
                    self.render_frame();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.sync_video_playback_state();
        self.poll_background_events();

        if self.should_exit {
            if let Some(ref c) = self.login_cancel {
                c.store(true, Ordering::SeqCst);
            }
            self.save_settings();
            event_loop.exit();
            return;
        }

        if let Some((_, at)) = self.status_toast {
            if at.elapsed() >= Duration::from_secs(3) {
                self.status_toast = None;
                self.needs_repaint = true;
            }
        }

        let is_playing = self.audio.is_playing();
        let recently_interacting = self.last_interaction.elapsed() < Duration::from_millis(350);
        let has_pending_suggest = self.pending_suggest.is_some();
        let has_skeleton = self.home_loading
            || self.home_loading_more
            || self.explore_loading
            || self.search_loading
            || self.library_loading
            || self.playlist_loading
            || self.artist_loading
            || self.auth_busy
            || self.loading_track
            || (self.player_overlay_open && (self.lyrics_loading || self.related_loading))
            || (self.search_dropdown_open && self.search_suggest_loading);

        let elapsed = self.last_render.elapsed();
        let egui_due = self
            .next_egui_repaint
            .map(|t| Instant::now() >= t)
            .unwrap_or(false);
        if self.window_visible {
            let interval = if has_skeleton {
                Duration::from_millis(33)
            } else if is_playing {
                Duration::from_millis(250)
            } else {
                Duration::from_millis(1000)
            };
            let frame_ready = elapsed + Duration::from_millis(1) >= self.display_frame_interval;

            if self.needs_repaint
                || (egui_due && frame_ready)
                || ((is_playing || has_skeleton) && elapsed >= interval)
            {
                if let Some(ref win) = self.window {
                    win.request_redraw();
                }
            }
        }

        let is_video_playing =
            self.window_visible && self.player_overlay_open && self.video_mode && (self.video.is_active() || self.video_loading);
        let wake_in = if self.needs_repaint || recently_interacting || is_video_playing || egui_due {
            // Pace strictly to monitor refresh rate without double-sleeping on early wakeups
            self.display_frame_interval
                .saturating_sub(elapsed)
                .max(Duration::from_millis(1))
        } else if let Some(next_t) = self.next_egui_repaint {
            next_t
                .saturating_duration_since(Instant::now())
                .clamp(self.display_frame_interval, Duration::from_millis(120))
        } else if has_pending_suggest {
            Duration::from_millis(40)
        } else if !self.window_visible {
            Duration::from_millis(120)
        } else if is_playing {
            Duration::from_millis(100)
        } else {
            Duration::from_millis(150)
        };
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + wake_in));
    }
}

#[cfg(windows)]
fn apply_win32_dark_window_chrome(window: &Window) {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(handle) = window.window_handle() {
        if let RawWindowHandle::Win32(h) = handle.as_raw() {
            let hwnd = h.hwnd.get() as windows_sys::Win32::Foundation::HWND;
            let use_dark: i32 = 1;
            unsafe {
                // 1. Immersive dark titlebar (DWMWA_USE_IMMERSIVE_DARK_MODE = 20)
                windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
                    hwnd,
                    20,
                    &use_dark as *const _ as *const _,
                    std::mem::size_of::<i32>() as u32,
                );
                // 2. Replace Win32 class background brush with solid #030303 so opening or
                //    restoring from the system tray NEVER flashes white!
                let dark_brush = windows_sys::Win32::Graphics::Gdi::CreateSolidBrush(0x0003_0303);
                if !dark_brush.is_null() {
                    windows_sys::Win32::UI::WindowsAndMessaging::SetClassLongPtrW(
                        hwnd,
                        windows_sys::Win32::UI::WindowsAndMessaging::GCLP_HBRBACKGROUND,
                        dark_brush as isize,
                    );
                }
            }
        }
    }
}

#[cfg(not(windows))]
fn apply_win32_dark_window_chrome(_window: &Window) {}

/// Decode the official YouTube Music logo (`assets/ytm_logo_144.png`) at crisp 64×64
/// for the Windows taskbar, Alt-Tab, and titlebar icon.
fn build_ytm_window_icon() -> Option<winit::window::Icon> {
    let img = image::load_from_memory(crate::ui::icons::OFFICIAL_YTM_LOGO_PNG).ok()?;
    let rgba = img
        .resize_exact(64, 64, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    winit::window::Icon::from_rgba(rgba.into_raw(), 64, 64).ok()
}
