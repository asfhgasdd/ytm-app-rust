use crate::config::{
    open_in_shell, AccentTheme, AppSettings, KeybindAction, PopupPosition,
};
use crate::hotkeys::HotkeyRegistrationReport;
use crate::images::ImageCache;
use crate::model::{
    ArtistDetail, AudioQuality, LibraryData, MoodChip, PlaylistDetail, RankTrend, SearchFilter,
    SearchResults, Shelf, ShelfItem, ShelfItemKind, ShelfLayout, Track, TrackLyrics, TrackRelated,
    VideoQuality,
};
use crate::offline::{format_bytes, OfflineManager};
use crate::ui::icons::{draw_ytm_logo, icon_button, paint_icon, paint_share_brand_icon, Icon};
use crate::ui::theme::{
    accent_color, badge_pill, draw_thumb, paint_blurred_cover_backdrop, render_skeleton_card_grid,
    render_skeleton_lyrics, render_skeleton_playlist_view, render_skeleton_search_view,
    render_skeleton_shelves, render_skeleton_track_rows, render_track_row, skeleton_rect,
    TrackRowAction, AMBER_WARN, BG_CHIP, BG_SURFACE, GREEN_OFFLINE, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY,
};
use egui::{pos2, Color32, CornerRadius, Frame, Margin, RichText, ScrollArea, Sense, Stroke, Ui, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTab {
    Home,
    Explore,
    Library,
    Downloads,
    Search,
    Playlist,
    Artist,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibrarySubTab {
    All,
    Playlists,
    Liked,
    Albums,
    Artists,
    Profiles,
    Podcasts,
    History,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibrarySort {
    #[default]
    RecentlyPlayed,
    AToZ,
    ZToA,
}

impl LibrarySort {
    pub fn label(self) -> &'static str {
        match self {
            LibrarySort::RecentlyPlayed => "Recently played",
            LibrarySort::AToZ => "A to Z",
            LibrarySort::ZToA => "Z to A",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadsSubTab {
    All,
    Playlists,
    Songs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerOverlayTab {
    UpNext,
    Lyrics,
    Related,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSubTab {
    Account,
    PlaybackOffline,
    PopupNotification,
    Keybinds,
    Appearance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistSort {
    Default,
    Title,
    Artist,
    Duration,
}

impl PlaylistSort {
    pub fn label(self) -> &'static str {
        match self {
            PlaylistSort::Default => "Sort",
            PlaylistSort::Title => "Sort: Title",
            PlaylistSort::Artist => "Sort: Artist",
            PlaylistSort::Duration => "Sort: Duration",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            PlaylistSort::Default => PlaylistSort::Title,
            PlaylistSort::Title => PlaylistSort::Artist,
            PlaylistSort::Artist => PlaylistSort::Duration,
            PlaylistSort::Duration => PlaylistSort::Default,
        }
    }
}

pub enum UiIntent {
    PlayTrack { track: Track, start_radio: bool },
    PlayList { tracks: Vec<Track>, start_index: usize, shuffle: bool },
    PlayNextTrack(Track),
    AddToQueue(Track),
    StartTrackMix(Track),
    ToggleLikeTrack(Track),
    ToggleDislikeTrack(Track),
    OpenTrackMenu { track: Track, anchor: egui::Pos2 },
    OpenSaveToPlaylist(Vec<Track>),
    AddTracksToPlaylist {
        browse_id: String,
        playlist_title: String,
        tracks: Vec<Track>,
    },
    OpenCreatePlaylistModal,
    CreatePlaylist {
        title: String,
        description: String,
        privacy: String,
    },
    ToggleSubscribeArtist {
        channel_id: String,
        subscribe: bool,
    },
    ShareTrack(Track),
    DownloadTrack(Track),
    DownloadMany(Vec<Track>),
    DownloadPlaylist(PlaylistDetail),
    OpenOfflinePlaylist(String),
    DeleteOfflinePlaylist(String),
    DeleteOffline(String),
    OpenBrowse { browse_id: String },
    PlayBrowse { browse_id: String, shuffle: bool },
    PlayNextMany(Vec<Track>),
    AddManyToQueue(Vec<Track>),
    StartPlaylistMix { browse_id: String, fallback_seed: Option<String> },
    CopyText { text: String, toast: String },
    SavePlaylistExternal(String),
    EditPlaylist {
        browse_id: String,
        title: String,
        description: String,
        privacy: String,
    },
    DeletePlaylist { browse_id: String, title: String },
    TogglePinPlaylist(String),
    RefreshHome,
    SelectHomeMood(Option<MoodChip>),
    LoadMoreHome,
    RefreshExplore,
    OpenExploreCategory {
        title: String,
        browse_id: String,
        params: Option<String>,
    },
    BackToExplore,
    RunSearch { query: String, filter: SearchFilter },
    RefreshLibrary,
    RescanDownloads,
    ToggleOfflineMode(bool),
    RemoveQueueAt(usize),
    MoveQueue { from: usize, to: usize },
    JumpQueue(usize),
    ClearQueue,
    SeekTo(f64),
    TogglePlayPause,
    SetVideoMode(bool),
    ToggleVideoFullscreen,
    SetVideoQuality(VideoQuality),
    OpenVideoPlayer(Track),
    RefreshLyrics,
    RefreshRelated,
    StartGoogleSignIn,
    CancelGoogleSignIn,
    SignOut,
    TestPopup,
    StartRecordingKeybind(KeybindAction),
    CancelRecordingKeybind,
    ClearKeybind(KeybindAction),
    ResetDefaultKeybinds,
    SettingsChanged,
    HotkeysChanged,
    DiscordRpcChanged,
    ApplyDownloadDir(String),
    GoToTab(NavTab),
    GoToSettingsSubTab(SettingsSubTab),
}

pub struct ViewCtx<'a> {
    pub settings: &'a mut AppSettings,
    pub offline: &'a OfflineManager,
    pub images: &'a mut ImageCache,
    pub current_track: Option<&'a Track>,
    pub queue: &'a [Track],
    pub queue_index: Option<usize>,
    pub hotkey_report: &'a HotkeyRegistrationReport,
    pub recording_keybind: Option<KeybindAction>,
    pub discord_connected: bool,
    pub session_expired: bool,
    pub playlist_sort: &'a mut PlaylistSort,
    pub playlist_menu_open: &'a mut bool,
    pub playlist_find_open: &'a mut bool,
    pub playlist_find_query: &'a mut String,
    pub playlist_edit_open: &'a mut bool,
    pub playlist_edit_tab: &'a mut u8,
    pub playlist_edit_title: &'a mut String,
    pub playlist_edit_desc: &'a mut String,
    pub playlist_edit_privacy: &'a mut String,
    pub playlist_edit_voting: &'a mut String,
    pub playlist_privacy_menu_open: &'a mut bool,
    pub playlist_voting_menu_open: &'a mut bool,
    pub playlist_collab_enabled: &'a mut bool,
    pub playlist_collab_allow_new: &'a mut bool,
    pub playlist_share_open: &'a mut bool,
    pub playlist_confirm_delete: &'a mut bool,
    pub auth_busy: bool,
    pub auth_status_msg: Option<&'a (bool, String)>,
    pub download_dir_draft: &'a mut String,
    pub download_filter: &'a mut String,
    pub downloads_subtab: &'a mut DownloadsSubTab,
    pub search_input: &'a mut String,
    pub search_filter: &'a mut SearchFilter,
    pub search_loading: bool,
    pub search_results: Option<&'a SearchResults>,
    pub home_loading: bool,
    pub home_loading_more: bool,
    pub home_has_more: bool,
    pub home_chips: &'a [MoodChip],
    pub home_shelves: &'a [Shelf],
    pub home_backdrop_url: Option<&'a str>,
    pub home_error: Option<&'a str>,
    pub active_mood: &'a mut Option<String>,
    pub explore_loading: bool,
    pub explore_shelves: &'a [Shelf],
    pub explore_category_title: Option<&'a str>,
    pub library_loading: bool,
    pub library_data: &'a LibraryData,
    pub library_subtab: &'a mut LibrarySubTab,
    pub library_sort: &'a mut LibrarySort,
    pub library_sort_menu_open: &'a mut bool,
    pub playlist_loading: bool,
    pub playlist_detail: Option<&'a PlaylistDetail>,
    pub artist_loading: bool,
    pub artist_detail: Option<&'a ArtistDetail>,
    pub artist_bio_expanded: &'a mut bool,
    pub settings_subtab: &'a mut SettingsSubTab,
    pub player_overlay_tab: &'a mut PlayerOverlayTab,
    pub lyrics_loading: bool,
    pub current_lyrics: Option<&'a TrackLyrics>,
    pub related_loading: bool,
    pub current_related: Option<&'a TrackRelated>,
    pub video_mode: bool,
    pub video_loading: bool,
    pub video_texture: Option<&'a egui::TextureHandle>,
    pub video_active_info: Option<&'a crate::video::ActiveVideoInfo>,
    pub video_available_heights: &'a [u32],
    pub video_quality_menu_open: &'a mut bool,
    pub is_playing: bool,
    pub queue_source_label: &'a str,
    pub playback_pos_secs: f64,
    pub backdrop_total_h: f32,
}

const MOOD_CHIPS: &[&str] = &["Relax", "Energize", "Workout", "Commute", "Focus", "Feel good"];

/// Clean white YTM primary pill button ("Play", "Play all", "Sign in").
pub fn ytm_white_pill_btn(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(13.5).strong().color(Color32::BLACK))
            .fill(Color32::WHITE)
            .corner_radius(CornerRadius::same(18))
            .min_size(Vec2::new(88.0, 34.0)),
    )
}

/// Clean translucent YTM outline pill button ("Shuffle", "Download").
pub fn ytm_outline_pill_btn(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(13.5).strong().color(TEXT_PRIMARY))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(72, 72, 72)))
            .corner_radius(CornerRadius::same(18))
            .min_size(Vec2::new(88.0, 34.0)),
    )
}

/// Frameless YouTube Music desktop square/circle/widescreen artwork card
/// (2-line titles + centered Play triangle on songs & 16:9 music videos).
fn render_ytm_shelf_item(
    ui: &mut Ui,
    item: &ShelfItem,
    accent: Color32,
    images: &mut ImageCache,
    intents: &mut Vec<UiIntent>,
) {
    let is_wide = item.is_widescreen;
    let art_w = if is_wide { 296.0_f32 } else { 176.0_f32 };
    let art_h = if is_wide { 166.0_f32 } else { 176.0_f32 };
    let card_size = Vec2::new(art_w, art_h + 68.0);
    // Viewport visibility culling: skip loading/decoding/painting cards scrolled outside the viewport
    // (with 220px lookahead margin so scrolling in is instant and off-screen cards never thrash cache!)
    let expected_rect = egui::Rect::from_min_size(ui.cursor().min, card_size);
    if !ui.clip_rect().expand(220.0).intersects(expected_rect) {
        ui.allocate_exact_size(card_size, Sense::hover());
        return;
    }

    let is_circle = item.is_circle || matches!(item.kind, ShelfItemKind::Artist { .. });
    let is_track = matches!(item.kind, ShelfItemKind::Track(_));
    let rounding = if is_circle && !is_wide {
        (art_w * 0.5) as u8
    } else if is_wide {
        8
    } else {
        10
    };

    ui.allocate_ui_with_layout(
        card_size,
        egui::Layout::top_down(egui::Align::LEFT),
        |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let tex = if is_wide {
                images.get_or_load_wide(None, item.thumbnail_url.as_deref())
            } else {
                images.get_or_load(None, item.thumbnail_url.as_deref())
            };
            let art_resp = draw_thumb(
                ui,
                tex.as_ref(),
                Vec2::new(art_w, art_h),
                rounding,
                accent,
                !is_track && !is_wide,
            );

            // Real desktop music.youtube.com shows a crisp centered white Play triangle on Song & Video cards!
            if is_track || is_wide {
                if art_resp.hovered() {
                    ui.painter().rect_filled(
                        art_resp.rect,
                        CornerRadius::same(rounding),
                        Color32::from_rgba_premultiplied(0, 0, 0, 95),
                    );
                }
                let p = ui.painter();
                let c = art_resp.rect.center();
                if is_wide {
                    // Clean solid white play triangle on 16:9 New music videos (exact desktop YTM!)
                    p.circle_filled(c, 24.0, Color32::from_rgba_premultiplied(0, 0, 0, 60));
                    paint_icon(p, c, 28.0, Icon::Play, Color32::WHITE);
                } else {
                    p.circle_filled(c, 22.0, Color32::from_rgba_premultiplied(0, 0, 0, 85));
                    paint_icon(p, c, 24.0, Icon::Play, Color32::WHITE);
                }
            }

            ui.add_space(6.0);
            let title_max = if is_wide { 58 } else { 42 };
            let sub_max = if is_wide { 62 } else { 46 };
            let title_txt = truncate_str(&item.title, title_max);
            let sub_txt = truncate_str(&item.subtitle, sub_max);

            ui.set_max_width(art_w);
            let title_resp = ui.add(
                egui::Label::new(
                    RichText::new(title_txt)
                        .size(13.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                )
                .wrap()
                .sense(Sense::click()),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(sub_txt)
                        .size(12.5)
                        .color(TEXT_SECONDARY),
                )
                .wrap(),
            );

            if art_resp.clicked() || title_resp.clicked() {
                match &item.kind {
                    ShelfItemKind::Track(track) => {
                        if item.is_widescreen {
                            intents.push(UiIntent::OpenVideoPlayer(track.clone()));
                        } else {
                            intents.push(UiIntent::PlayTrack {
                                track: track.clone(),
                                start_radio: true,
                            });
                        }
                    }
                    ShelfItemKind::Playlist { browse_id, .. }
                    | ShelfItemKind::Album { browse_id }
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
        },
    );
}

/// Top 3 large Explore navigation cards (`New releases`, `Charts`, `Moods & genres`)
/// matching desktop `music.youtube.com/explore` 1:1.
fn render_ytm_explore_nav_cards(
    ui: &mut Ui,
    items: &[ShelfItem],
    intents: &mut Vec<UiIntent>,
) {
    if items.is_empty() {
        return;
    }
    let gap = 16.0_f32;
    let count = items.len().min(4);
    let avail = ui.available_width();
    let card_w = ((avail - gap * ((count as f32) - 1.0)) / (count as f32)).max(180.0);
    let card_h = 98.0_f32;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for item in items.iter().take(count) {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
            let bg = if resp.hovered() {
                Color32::from_rgb(44, 44, 44)
            } else {
                Color32::from_rgb(33, 33, 33)
            };
            let p = ui.painter();
            p.rect_filled(rect, CornerRadius::same(12), bg);

            let low = item.title.to_lowercase();
            let icon_kind = if low.contains("chart") {
                Icon::Charts
            } else if low.contains("mood") || low.contains("genre") {
                Icon::Moods
            } else if low.contains("release") {
                Icon::NewReleases
            } else {
                match &item.kind {
                    ShelfItemKind::Category { icon_type, .. } => {
                        let it = icon_type.as_deref().unwrap_or("").to_uppercase();
                        if it.contains("TREND") || it.contains("CHART") {
                            Icon::Charts
                        } else if it.contains("MOOD") || it.contains("EMOT") || it.contains("SENTIMENT") {
                            Icon::Moods
                        } else {
                            Icon::NewReleases
                        }
                    }
                    _ => Icon::NewReleases,
                }
            };

            paint_icon(
                p,
                pos2(rect.left() + 28.0, rect.top() + 30.0),
                20.0,
                icon_kind,
                TEXT_PRIMARY,
            );
            p.text(
                pos2(rect.left() + 18.0, rect.bottom() - 22.0),
                egui::Align2::LEFT_CENTER,
                &item.title,
                egui::FontId::proportional(19.0),
                TEXT_PRIMARY,
            );

            if resp.clicked() {
                match &item.kind {
                    ShelfItemKind::Category {
                        browse_id, params, ..
                    } => {
                        intents.push(UiIntent::OpenExploreCategory {
                            title: item.title.clone(),
                            browse_id: browse_id.clone(),
                            params: params.clone(),
                        });
                    }
                    ShelfItemKind::Playlist { browse_id, .. }
                    | ShelfItemKind::Album { browse_id }
                    | ShelfItemKind::Artist { browse_id } => {
                        intents.push(UiIntent::OpenBrowse {
                            browse_id: browse_id.clone(),
                        });
                    }
                    _ => {}
                }
            }
        }
    });
}

/// 4-row column of colored-left-stripe Mood & Genre pills matching desktop
/// `music.youtube.com/explore` "Moods & genres" shelf 1:1.
fn render_ytm_mood_column(
    ui: &mut Ui,
    col_items: &[ShelfItem],
    rows_per_col: usize,
    intents: &mut Vec<UiIntent>,
) {
    let pill_w = 196.0_f32;
    let pill_h = 48.0_f32;
    let gap_y = 12.0_f32;
    let rows = rows_per_col.max(1);
    let col_h = pill_h * (rows as f32) + gap_y * ((rows - 1) as f32);
    let col_size = Vec2::new(pill_w, col_h);

    let expected_rect = egui::Rect::from_min_size(ui.cursor().min, col_size);
    if !ui.clip_rect().expand(260.0).intersects(expected_rect) {
        ui.allocate_exact_size(col_size, Sense::hover());
        return;
    }

    ui.allocate_ui_with_layout(col_size, egui::Layout::top_down(egui::Align::LEFT), |ui| {
        ui.spacing_mut().item_spacing.y = gap_y;
        for item in col_items {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(pill_w, pill_h), Sense::click());
            let bg = if resp.hovered() {
                Color32::from_rgb(46, 46, 46)
            } else {
                Color32::from_rgb(33, 33, 33)
            };
            let stripe_color = match &item.kind {
                ShelfItemKind::Category {
                    stripe_rgb: Some([r, g, b]),
                    ..
                } => Color32::from_rgb(*r, *g, *b),
                _ => Color32::from_rgb(160, 160, 160),
            };
            let p = ui.painter();
            p.rect_filled(rect, CornerRadius::same(6), bg);
            // 6px left colored accent stripe with rounded left corners
            let stripe_rect = egui::Rect::from_min_size(rect.min, Vec2::new(6.0, pill_h));
            p.rect_filled(
                stripe_rect,
                CornerRadius {
                    nw: 6,
                    sw: 6,
                    ne: 0,
                    se: 0,
                },
                stripe_color,
            );
            let label_txt = truncate_str(&item.title, 24);
            p.text(
                pos2(rect.left() + 18.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label_txt,
                egui::FontId::proportional(13.5),
                TEXT_PRIMARY,
            );

            if resp.clicked() {
                if let ShelfItemKind::Category {
                    browse_id, params, ..
                } = &item.kind
                {
                    intents.push(UiIntent::OpenExploreCategory {
                        title: item.title.clone(),
                        browse_id: browse_id.clone(),
                        params: params.clone(),
                    });
                }
            }
        }
    });
}

/// 4-row vertical compact song column matching real desktop `music.youtube.com`
/// "Song mixes", "Quick picks", and "Long listens" shelves!
fn render_ytm_compact_column(
    ui: &mut Ui,
    col_items: &[ShelfItem],
    rows_per_col: usize,
    accent: Color32,
    images: &mut ImageCache,
    intents: &mut Vec<UiIntent>,
) {
    let col_w = 368.0_f32;
    let row_h = 60.0_f32;
    let col_h = row_h * (rows_per_col.max(1) as f32);
    let col_size = Vec2::new(col_w, col_h);

    let expected_rect = egui::Rect::from_min_size(ui.cursor().min, col_size);
    if !ui.clip_rect().expand(260.0).intersects(expected_rect) {
        ui.allocate_exact_size(col_size, Sense::hover());
        return;
    }

    ui.allocate_ui_with_layout(col_size, egui::Layout::top_down(egui::Align::LEFT), |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for item in col_items {
            let r_rect = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(col_w, row_h - 2.0));
            let row_hovered = ui.rect_contains_pointer(r_rect);
            let row_bg = if row_hovered {
                Color32::from_rgba_premultiplied(16, 16, 16, 16)
            } else {
                Color32::TRANSPARENT
            };

            let mut clicked = false;
            Frame::new()
                .fill(row_bg)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(6, 5))
                .show(ui, |ui| {
                    ui.set_width(col_w - 12.0);
                    ui.horizontal(|ui| {
                        let tex = images.get_or_load_row(None, item.thumbnail_url.as_deref());
                        let thumb_round = if item.is_circle || matches!(item.kind, ShelfItemKind::Artist { .. }) {
                            24
                        } else {
                            6
                        };
                        let art_resp = draw_thumb(ui, tex.as_ref(), Vec2::splat(48.0), thumb_round, accent, false);
                        if row_hovered && matches!(item.kind, ShelfItemKind::Track(_)) {
                            ui.painter().rect_filled(
                                art_resp.rect,
                                CornerRadius::same(thumb_round),
                                Color32::from_rgba_premultiplied(0, 0, 0, 125),
                            );
                            paint_icon(ui.painter(), art_resp.rect.center(), 18.0, Icon::Play, Color32::WHITE);
                        }
                        if art_resp.clicked() {
                            clicked = true;
                        }

                        // Optional chart rank & trend indicator (`▲ 1`, `▼ 2`, `• 3` on Explore Top songs & Trending!)
                        let rank_w = if let Some(ref rank_str) = item.rank {
                            ui.add_space(8.0);
                            let has_trend = item.rank_trend != RankTrend::None;
                            let w = if has_trend { 44.0 } else { 28.0 };
                            let (rk_rect, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
                            let p = ui.painter();
                            let cy = rk_rect.center().y;
                            if has_trend {
                                let ix = rk_rect.left() + 8.0;
                                match item.rank_trend {
                                    RankTrend::Up => {
                                        let green = Color32::from_rgb(43, 166, 64);
                                        p.add(egui::Shape::convex_polygon(
                                            vec![
                                                pos2(ix, cy - 4.0),
                                                pos2(ix + 5.5, cy + 3.5),
                                                pos2(ix - 5.5, cy + 3.5),
                                            ],
                                            green,
                                            Stroke::NONE,
                                        ));
                                    }
                                    RankTrend::Down => {
                                        let red = Color32::from_rgb(255, 78, 69);
                                        p.add(egui::Shape::convex_polygon(
                                            vec![
                                                pos2(ix - 5.5, cy - 3.5),
                                                pos2(ix + 5.5, cy - 3.5),
                                                pos2(ix, cy + 4.0),
                                            ],
                                            red,
                                            Stroke::NONE,
                                        ));
                                    }
                                    RankTrend::Neutral => {
                                        p.circle_filled(pos2(ix, cy), 2.5, Color32::from_rgb(150, 150, 150));
                                    }
                                    RankTrend::None => {}
                                }
                                p.text(
                                    pos2(rk_rect.left() + 26.0, cy),
                                    egui::Align2::CENTER_CENTER,
                                    rank_str,
                                    egui::FontId::proportional(13.5),
                                    TEXT_PRIMARY,
                                );
                            } else {
                                p.text(
                                    pos2(rk_rect.center().x, cy),
                                    egui::Align2::CENTER_CENTER,
                                    rank_str,
                                    egui::FontId::proportional(13.5),
                                    TEXT_PRIMARY,
                                );
                            }
                            w + 8.0
                        } else {
                            0.0
                        };

                        ui.add_space(8.0);

                        let dur_text = match &item.kind {
                            ShelfItemKind::Track(t) => t
                                .duration_text
                                .as_deref()
                                .filter(|s| !s.is_empty())
                                .map(|s| s.to_string()),
                            _ => None,
                        };
                        let right_reserve = if row_hovered {
                            64.0
                        } else if dur_text.is_some() && item.rank.is_none() {
                            54.0
                        } else {
                            8.0
                        };
                        let text_w = (col_w - 12.0 - 48.0 - rank_w - 16.0 - right_reserve).max(110.0);

                        ui.allocate_ui_with_layout(
                            Vec2::new(text_w, 46.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                ui.add_space(4.0);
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
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&item.subtitle)
                                            .size(12.5)
                                            .color(TEXT_SECONDARY),
                                    )
                                    .truncate(),
                                );
                            },
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if row_hovered {
                                if let ShelfItemKind::Track(track) = &item.kind {
                                    let more_r = icon_button(
                                        ui,
                                        Icon::MoreVert,
                                        14.0,
                                        26.0,
                                        TEXT_SECONDARY,
                                        Color32::WHITE,
                                        "Action menu",
                                    );
                                    if more_r.clicked() {
                                        intents.push(UiIntent::OpenTrackMenu {
                                            track: track.clone(),
                                            anchor: more_r.rect.left_bottom(),
                                        });
                                    }
                                    if icon_button(
                                        ui,
                                        Icon::ThumbUp,
                                        13.0,
                                        26.0,
                                        TEXT_SECONDARY,
                                        Color32::WHITE,
                                        "Like",
                                    )
                                    .clicked()
                                    {
                                        intents.push(UiIntent::ToggleLikeTrack(track.clone()));
                                    }
                                }
                            } else if item.rank.is_none() {
                                if let Some(ref dt) = dur_text {
                                    ui.label(RichText::new(dt).size(12.0).color(TEXT_MUTED));
                                }
                            }
                        });
                    });
                });

            if clicked {
                match &item.kind {
                    ShelfItemKind::Track(track) => intents.push(UiIntent::PlayTrack {
                        track: track.clone(),
                        start_radio: true,
                    }),
                    ShelfItemKind::Playlist { browse_id, .. }
                    | ShelfItemKind::Album { browse_id }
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
}

/// Exact desktop `music.youtube.com` filter/mood chip (`8px` rounded rectangle).
fn ytm_filter_chip(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    ui.add(
        egui::Button::new(
            RichText::new(label)
                .size(13.0)
                .color(if selected { Color32::BLACK } else { TEXT_PRIMARY }),
        )
        .fill(if selected {
            Color32::WHITE
        } else {
            Color32::from_rgb(28, 28, 28)
        })
        .stroke(if selected {
            Stroke::NONE
        } else {
            Stroke::new(1.0_f32, Color32::from_rgb(46, 46, 46))
        })
        .corner_radius(CornerRadius::same(8))
        .min_size(Vec2::new(0.0, 32.0)),
    )
}

fn render_shelves_list(
    ui: &mut Ui,
    shelves: &[Shelf],
    salt_prefix: &str,
    accent: Color32,
    images: &mut ImageCache,
    intents: &mut Vec<UiIntent>,
) {
    for (s_idx, shelf) in shelves.iter().enumerate() {
        // Explore top 3 full-width nav cards (`New releases`, `Charts`, `Moods & genres`)
        if shelf.layout == ShelfLayout::NavCards {
            render_ytm_explore_nav_cards(ui, &shelf.items, intents);
            ui.add_space(34.0);
            continue;
        }

        let scroll_id = ui.make_persistent_id((salt_prefix, "hscroll", s_idx));
        let offset_id = scroll_id.with("target_x");
        let mut target_x: Option<f32> = ui.ctx().data(|d| d.get_temp(offset_id));

        let is_compact = shelf.layout == ShelfLayout::CompactColumns;
        let is_mood_grid = shelf.layout == ShelfLayout::MoodGrid;
        let rows_per_col = shelf.rows_per_column.max(4);
        let num_cols = if is_compact || is_mood_grid {
            shelf.items.len().div_ceil(rows_per_col)
        } else {
            shelf.items.len()
        };
        let has_wide = !is_compact
            && !is_mood_grid
            && shelf.items.first().map(|it| it.is_widescreen).unwrap_or(false);
        let col_stride = if is_compact {
            388.0_f32
        } else if is_mood_grid {
            210.0_f32
        } else if has_wide {
            312.0_f32
        } else {
            192.0_f32
        };

        if !shelf.title.is_empty() {
            ui.horizontal(|ui| {
                // Optional circular header avatar (DRISSBIX / Hatsune Miku / DJ Javi26!)
                if let Some(ref thumb_url) = shelf.header_thumbnail_url {
                    let av = images.get_or_load_row(None, Some(thumb_url.as_str()));
                    draw_thumb(ui, av.as_ref(), Vec2::splat(44.0), 22, accent, false);
                    ui.add_space(12.0);
                }

                ui.vertical(|ui| {
                    if let Some(ref strap) = shelf.strapline {
                        ui.label(
                            RichText::new(strap.to_uppercase())
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                        );
                    }
                    ui.label(
                        RichText::new(&shelf.title)
                            .size(26.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let step = (ui.available_width() * 0.72).clamp(360.0, 780.0);
                    let cur_x: f32 = ui
                        .ctx()
                        .data(|d| d.get_temp(scroll_id.with("cur_x")))
                        .unwrap_or(0.0);
                    let max_x: f32 =
                        ((num_cols as f32) * col_stride - ui.available_width()).max(0.0);

                    // Circular `>` next arrow button (exact desktop music.youtube.com!)
                    let next_btn = egui::Button::new(
                        RichText::new("›")
                            .size(18.0)
                            .color(if cur_x < max_x - 4.0 {
                                TEXT_PRIMARY
                            } else {
                                TEXT_MUTED
                            }),
                    )
                    .fill(Color32::from_rgb(22, 22, 22))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(52, 52, 52)))
                    .corner_radius(CornerRadius::same(16))
                    .min_size(Vec2::splat(32.0));
                    if ui.add(next_btn).on_hover_text("Scroll right").clicked() {
                        target_x = Some((cur_x + step).min(max_x));
                    }

                    // Circular `<` prev arrow button
                    let prev_btn = egui::Button::new(
                        RichText::new("‹")
                            .size(18.0)
                            .color(if cur_x > 4.0 {
                                TEXT_PRIMARY
                            } else {
                                TEXT_MUTED
                            }),
                    )
                    .fill(Color32::from_rgb(22, 22, 22))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(52, 52, 52)))
                    .corner_radius(CornerRadius::same(16))
                    .min_size(Vec2::splat(32.0));
                    if ui.add(prev_btn).on_hover_text("Scroll left").clicked() {
                        target_x = Some((cur_x - step).max(0.0));
                    }

                    // Optional `Play all` or `More` pill button matching desktop YTM!
                    let more_lbl = shelf.more_label.as_deref().or_else(|| {
                        if is_compact && shelf.items.first().and_then(|i| i.rank.as_ref()).is_none()
                        {
                            Some("Play all")
                        } else {
                            None
                        }
                    });
                    if let Some(lbl) = more_lbl {
                        ui.add_space(6.0);
                        let pill = egui::Button::new(
                            RichText::new(lbl).size(12.5).strong().color(TEXT_PRIMARY),
                        )
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(66, 66, 66)))
                        .corner_radius(CornerRadius::same(16))
                        .min_size(Vec2::new(56.0, 30.0));
                        if ui.add(pill).clicked() {
                            if lbl.eq_ignore_ascii_case("play all")
                                || shelf.more_browse_id.is_none()
                            {
                                let tracks: Vec<Track> = shelf
                                    .items
                                    .iter()
                                    .filter_map(|it| match &it.kind {
                                        ShelfItemKind::Track(t) => Some(t.clone()),
                                        _ => None,
                                    })
                                    .collect();
                                if !tracks.is_empty() {
                                    intents.push(UiIntent::PlayList {
                                        tracks,
                                        start_index: 0,
                                        shuffle: false,
                                    });
                                } else if let Some(ref bid) = shelf.more_browse_id {
                                    if bid.starts_with("FEmusic_") {
                                        intents.push(UiIntent::OpenExploreCategory {
                                            title: shelf.title.clone(),
                                            browse_id: bid.clone(),
                                            params: None,
                                        });
                                    } else {
                                        intents.push(UiIntent::OpenBrowse {
                                            browse_id: bid.clone(),
                                        });
                                    }
                                } else if max_x > 4.0 {
                                    target_x = Some((cur_x + step).min(max_x));
                                }
                            } else if let Some(ref bid) = shelf.more_browse_id {
                                if bid.starts_with("FEmusic_") {
                                    intents.push(UiIntent::OpenExploreCategory {
                                        title: shelf.title.clone(),
                                        browse_id: bid.clone(),
                                        params: None,
                                    });
                                } else {
                                    intents.push(UiIntent::OpenBrowse {
                                        browse_id: bid.clone(),
                                    });
                                }
                            }
                        }
                    }
                });
            });
            ui.add_space(14.0);
        }

        let horiz_intent = ui.input(|i| i.modifiers.shift || i.smooth_scroll_delta.x.abs() > 0.1);
        let mut sa = ScrollArea::horizontal()
            .id_salt((salt_prefix, s_idx))
            .drag_to_scroll(false)
            .enable_scrolling(horiz_intent);
        if let Some(tx) = target_x.take() {
            sa = sa.horizontal_scroll_offset(tx);
            ui.ctx().data_mut(|d| d.remove::<f32>(offset_id));
        }
        let out = sa.show(ui, |ui| {
            ui.horizontal_top(|ui| {
                if is_mood_grid {
                    for chunk in shelf.items.chunks(rows_per_col) {
                        render_ytm_mood_column(ui, chunk, rows_per_col, intents);
                        ui.add_space(14.0);
                    }
                } else if is_compact {
                    for chunk in shelf.items.chunks(rows_per_col) {
                        render_ytm_compact_column(ui, chunk, rows_per_col, accent, images, intents);
                        ui.add_space(20.0);
                    }
                } else {
                    for item in &shelf.items {
                        render_ytm_shelf_item(ui, item, accent, images, intents);
                        ui.add_space(16.0);
                    }
                }
            });
        });
        ui.ctx()
            .data_mut(|d| d.insert_temp(scroll_id.with("cur_x"), out.state.offset.x));
        ui.add_space(34.0);
    }
}

pub fn render_home(ui: &mut Ui, v: &mut ViewCtx<'_>, intents: &mut Vec<UiIntent>) {
    let accent = accent_color(v.settings.accent);

    if v.settings.offline_mode {
        Frame::new()
            .fill(BG_SURFACE)
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::same(18))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("You're offline").size(18.0).strong().color(TEXT_PRIMARY));
                        ui.label(
                            RichText::new("Play your downloaded songs below or reconnect anytime.")
                                .size(13.0)
                                .color(TEXT_SECONDARY),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ytm_white_pill_btn(ui, "Go online").clicked() {
                            intents.push(UiIntent::ToggleOfflineMode(false));
                        }
                    });
                });
            });
        ui.add_space(18.0);

        let tracks = v.offline.list_tracks();
        if !tracks.is_empty() {
            ui.label(RichText::new("Downloaded songs").size(22.0).strong());
            ui.add_space(8.0);
            ScrollArea::vertical().drag_to_scroll(false).auto_shrink([false, false]).show(ui, |ui| {
                for (i, track) in tracks.iter().enumerate() {
                    let is_cur = v.current_track.map(|c| c.video_id == track.video_id).unwrap_or(false);
                    if let Some(act) = render_track_row(
                        ui,
                        Some(i),
                        track,
                        is_cur,
                        true,
                        None,
                        v.settings.compact_mode,
                        true,
                        false,
                        accent,
                        v.images,
                    ) {
                        match act {
                            TrackRowAction::Play => intents.push(UiIntent::PlayList {
                                tracks: tracks.clone(),
                                start_index: i,
                                shuffle: false,
                            }),
                            TrackRowAction::AddToQueue => intents.push(UiIntent::AddToQueue(track.clone())),
                            TrackRowAction::Like => intents.push(UiIntent::ToggleLikeTrack(track.clone())),
                            TrackRowAction::Dislike => intents.push(UiIntent::ToggleDislikeTrack(track.clone())),
                            TrackRowAction::OpenMenu(anchor) => intents.push(UiIntent::OpenTrackMenu {
                                track: track.clone(),
                                anchor,
                            }),
                            _ => {}
                        }
                    }
                }
            });
        }
        return;
    }

    // Paint Home / Mood banner backdrop seamlessly across the top hero (e.g. Workout hoop, subtle tint!)
    if let Some(bd_url) = v.home_backdrop_url {
        if let Some(bd) = v.images.get_blurred_backdrop(None, Some(bd_url)) {
            let full_rect = ui.max_rect();
            let total_h = v.backdrop_total_h;
            let bd_rect = egui::Rect::from_min_size(
                egui::pos2(full_rect.left() - 32.0, full_rect.top() - 20.0),
                Vec2::new(full_rect.width() + 64.0, (total_h - 64.0).max(200.0)),
            );
            paint_blurred_cover_backdrop(ui.painter(), bd_rect, &bd, 64.0 / total_h, 1.0);
        }
    }

    let mut sa = ScrollArea::vertical().drag_to_scroll(false)
        .id_salt("home_main_vertical_scroll")
        .auto_shrink([false, false]);
    if ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::new("home_reset_scroll"))).unwrap_or(false) {
        sa = sa.vertical_scroll_offset(0.0);
        ui.ctx().data_mut(|d| d.remove::<bool>(egui::Id::new("home_reset_scroll")));
    }

    let scroll_out = sa.show(ui, |ui| {
        // Authentic desktop YTM mood filter chips from FEmusic_home (scrolls naturally with Home!)
        ui.horizontal_wrapped(|ui| {
            if !v.home_chips.is_empty() {
                for chip in v.home_chips {
                    let active =
                        chip.is_selected || v.active_mood.as_deref() == Some(chip.label.as_str());
                    if ytm_filter_chip(ui, &chip.label, active).clicked() {
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(egui::Id::new("home_reset_scroll"), true));
                        if active {
                            *v.active_mood = None;
                            intents.push(UiIntent::SelectHomeMood(None));
                        } else {
                            *v.active_mood = Some(chip.label.clone());
                            intents.push(UiIntent::SelectHomeMood(Some(chip.clone())));
                        }
                    }
                }
            } else {
                for &mood in MOOD_CHIPS {
                    let active = v.active_mood.as_deref() == Some(mood);
                    let _ = ytm_filter_chip(ui, mood, active);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(
                    ui,
                    Icon::Refresh,
                    15.0,
                    32.0,
                    TEXT_SECONDARY,
                    Color32::WHITE,
                    "Refresh",
                )
                .clicked()
                {
                    intents.push(UiIntent::RefreshHome);
                }
            });
        });
        ui.add_space(20.0);

        if v.home_loading && v.home_shelves.is_empty() {
            render_skeleton_shelves(ui, 3);
            return;
        }

        if let Some(err) = v.home_error {
            Frame::new()
                .fill(BG_SURFACE)
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.label(RichText::new("Unable to connect to YouTube Music").strong());
                    ui.label(RichText::new(err).size(12.5).color(TEXT_SECONDARY));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ytm_white_pill_btn(ui, "Retry").clicked() {
                            intents.push(UiIntent::RefreshHome);
                        }
                        if ytm_outline_pill_btn(ui, "Go offline").clicked() {
                            intents.push(UiIntent::ToggleOfflineMode(true));
                        }
                    });
                });
            ui.add_space(12.0);
        }

        render_shelves_list(ui, v.home_shelves, "home_shelf", accent, v.images, intents);
        if v.home_loading_more {
            render_skeleton_shelves(ui, 1);
        }
    });

    // Infinite scroll: load next Home continuation automatically when nearing the bottom!
    if v.home_has_more && !v.home_loading && !v.home_loading_more {
        let max_scroll = (scroll_out.content_size.y - scroll_out.inner_rect.height()).max(0.0);
        if scroll_out.state.offset.y >= max_scroll - 320.0 {
            intents.push(UiIntent::LoadMoreHome);
        }
    }
}

pub fn render_explore(ui: &mut Ui, v: &mut ViewCtx<'_>, intents: &mut Vec<UiIntent>) {
    let accent = accent_color(v.settings.accent);

    if v.settings.offline_mode {
        ui.label(RichText::new("Explore is unavailable while offline.").color(TEXT_SECONDARY));
        return;
    }

    // Root Explore on desktop music.youtube.com has NO "Explore" heading — it starts
    // directly with the 3 large nav cards (`New releases`, `Charts`, `Moods & genres`)!
    // Category sub-pages show a clean `‹ Explore` back pill + category title.
    if let Some(cat_title) = v.explore_category_title {
        ui.horizontal(|ui| {
            let back_btn = egui::Button::new(
                RichText::new("‹  Explore")
                    .size(13.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            )
            .fill(Color32::from_rgb(28, 28, 28))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(52, 52, 52)))
            .corner_radius(CornerRadius::same(16))
            .min_size(Vec2::new(84.0, 32.0));
            if ui.add(back_btn).clicked() {
                intents.push(UiIntent::BackToExplore);
            }
            ui.add_space(12.0);
            ui.label(
                RichText::new(cat_title)
                    .size(26.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(
                    ui,
                    Icon::Refresh,
                    15.0,
                    32.0,
                    TEXT_SECONDARY,
                    Color32::WHITE,
                    "Refresh Explore",
                )
                .clicked()
                {
                    intents.push(UiIntent::BackToExplore);
                    intents.push(UiIntent::RefreshExplore);
                }
            });
        });
        ui.add_space(18.0);
    }

    if v.explore_loading && v.explore_shelves.is_empty() {
        ScrollArea::vertical().drag_to_scroll(false)
            .id_salt("explore_skeleton_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if v.explore_category_title.is_none() {
                    let gap = 16.0_f32;
                    let w = ((ui.available_width() - gap * 2.0) / 3.0).max(180.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for i in 0..3 {
                            skeleton_rect(ui, Vec2::new(w, 98.0), 12, i as f32 * 0.14);
                        }
                    });
                    ui.add_space(30.0);
                }
                render_skeleton_shelves(ui, 3);
            });
        return;
    }

    ScrollArea::vertical().drag_to_scroll(false)
        .id_salt(("explore_main_scroll", v.explore_category_title.unwrap_or("root")))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            render_shelves_list(
                ui,
                v.explore_shelves,
                "explore_shelf",
                accent,
                v.images,
                intents,
            );
        });
}

pub fn render_search(ui: &mut Ui, v: &mut ViewCtx<'_>, intents: &mut Vec<UiIntent>) {
    let accent = accent_color(v.settings.accent);

    if v.settings.offline_mode {
        ui.label(RichText::new("Search is unavailable while offline.").color(TEXT_SECONDARY));
        ui.add_space(8.0);
        if ytm_white_pill_btn(ui, "Downloads").clicked() {
            intents.push(UiIntent::GoToTab(NavTab::Downloads));
        }
        return;
    }

    // Category filter chips (exact desktop YTM toggleable `8px` rounded chips)
    ui.horizontal_wrapped(|ui| {
        for filter in [
            SearchFilter::Songs,
            SearchFilter::Videos,
            SearchFilter::Albums,
            SearchFilter::Playlists,
            SearchFilter::Artists,
            SearchFilter::Profiles,
            SearchFilter::Podcasts,
        ] {
            let selected = *v.search_filter == filter;
            if ytm_filter_chip(ui, filter.label(), selected).clicked() {
                let next_filter = if selected { SearchFilter::All } else { filter };
                *v.search_filter = next_filter;
                if !v.search_input.trim().is_empty() {
                    intents.push(UiIntent::RunSearch {
                        query: v.search_input.trim().to_string(),
                        filter: next_filter,
                    });
                }
            }
        }
    });
    ui.add_space(16.0);

    if v.search_loading {
        ScrollArea::vertical().drag_to_scroll(false).auto_shrink([false, false]).show(ui, |ui| {
            render_skeleton_search_view(ui, v.settings.compact_mode);
        });
        return;
    }

    let Some(results) = v.search_results else {
        if !v.settings.recent_searches.is_empty() {
            ui.label(RichText::new("Recent searches").size(16.0).strong().color(TEXT_SECONDARY));
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                for q in v.settings.recent_searches.clone() {
                    let btn = egui::Button::new(RichText::new(&q).size(13.0).color(TEXT_PRIMARY))
                        .fill(BG_CHIP)
                        .corner_radius(CornerRadius::same(16));
                    if ui.add(btn).clicked() {
                        *v.search_input = q.clone();
                        intents.push(UiIntent::RunSearch {
                            query: q,
                            filter: *v.search_filter,
                        });
                    }
                }
            });
        } else {
            ui.label(
                RichText::new("Use the search bar above to find songs, artists, albums, or playlists.")
                    .color(TEXT_MUTED),
            );
        }
        return;
    };

    ScrollArea::vertical().drag_to_scroll(false).auto_shrink([false, false]).show(ui, |ui| {
        // Exact YouTube Music desktop "Top result" featured card (like CROMATICO EP card!)
        if let Some(ref top) = results.top_result {
            ui.label(RichText::new("Top result").size(20.0).strong());
            ui.add_space(10.0);
            let card_inner_w = (ui.available_width().min(760.0) - 32.0).max(240.0);
            let card_resp = Frame::new()
                .fill(Color32::from_rgb(26, 26, 26))
                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(42, 42, 42)))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(card_inner_w, 88.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            let tex = v.images.get_or_load(None, top.thumbnail_url.as_deref());
                            let art_resp = draw_thumb(ui, tex.as_ref(), Vec2::splat(88.0), 8, accent, true);
                            ui.add_space(16.0);

                            let info_w = (card_inner_w - 88.0 - 16.0 - 200.0).max(120.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(info_w, 88.0),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    ui.add_space(18.0);
                                    let title_resp = ui.add(
                                        egui::Label::new(
                                            RichText::new(&top.title)
                                                .size(20.0)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        )
                                        .truncate()
                                        .sense(Sense::click()),
                                    );
                                    ui.add_space(4.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&top.subtitle)
                                                .size(13.5)
                                                .color(TEXT_SECONDARY),
                                        )
                                        .truncate(),
                                    );
                                    if title_resp.clicked() || art_resp.clicked() {
                                        match &top.kind {
                                            ShelfItemKind::Track(t) => intents.push(UiIntent::PlayTrack {
                                                track: t.clone(),
                                                start_radio: true,
                                            }),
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
                                                    title: top.title.clone(),
                                                    browse_id: browse_id.clone(),
                                                    params: params.clone(),
                                                });
                                            }
                                        }
                                    }
                                },
                            );

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                match &top.kind {
                                    ShelfItemKind::Track(t) => {
                                        if ytm_outline_pill_btn(ui, "Queue").clicked() {
                                            intents.push(UiIntent::AddToQueue(t.clone()));
                                        }
                                        if ytm_white_pill_btn(ui, "▶  Play").clicked() {
                                            intents.push(UiIntent::PlayTrack {
                                                track: t.clone(),
                                                start_radio: true,
                                            });
                                        }
                                    }
                                    ShelfItemKind::Album { browse_id }
                                    | ShelfItemKind::Playlist { browse_id, .. } => {
                                        if ytm_outline_pill_btn(ui, "Shuffle").clicked() {
                                            intents.push(UiIntent::PlayBrowse {
                                                browse_id: browse_id.clone(),
                                                shuffle: true,
                                            });
                                        }
                                        if ytm_white_pill_btn(ui, "▶  Play").clicked() {
                                            intents.push(UiIntent::PlayBrowse {
                                                browse_id: browse_id.clone(),
                                                shuffle: false,
                                            });
                                        }
                                    }
                                    ShelfItemKind::Artist { browse_id } => {
                                        if ytm_white_pill_btn(ui, "Open").clicked() {
                                            intents.push(UiIntent::OpenBrowse {
                                                browse_id: browse_id.clone(),
                                            });
                                        }
                                    }
                                    ShelfItemKind::Category {
                                        browse_id, params, ..
                                    } => {
                                        if ytm_white_pill_btn(ui, "Open").clicked() {
                                            intents.push(UiIntent::OpenExploreCategory {
                                                title: top.title.clone(),
                                                browse_id: browse_id.clone(),
                                                params: params.clone(),
                                            });
                                        }
                                    }
                                }
                            });
                        },
                    );
                });
            let _ = card_resp;
            ui.add_space(22.0);
        }

        if !results.tracks.is_empty() {
            ui.label(RichText::new("Songs").size(20.0).strong());
            ui.add_space(8.0);
            for track in &results.tracks {
                let is_cur = v.current_track.map(|c| c.video_id == track.video_id).unwrap_or(false);
                let is_dl = v.offline.is_downloaded(&track.video_id);
                let dl_st = v.offline.download_status(&track.video_id);
                if let Some(act) = render_track_row(
                    ui,
                    None,
                    track,
                    is_cur,
                    is_dl,
                    dl_st.as_ref(),
                    v.settings.compact_mode,
                    v.settings.offline_mode,
                    false,
                    accent,
                    v.images,
                ) {
                    match act {
                        TrackRowAction::Play => intents.push(UiIntent::PlayTrack {
                            track: track.clone(),
                            start_radio: true,
                        }),
                        TrackRowAction::AddToQueue => intents.push(UiIntent::AddToQueue(track.clone())),
                        TrackRowAction::Download => intents.push(UiIntent::DownloadTrack(track.clone())),
                        TrackRowAction::Like => intents.push(UiIntent::ToggleLikeTrack(track.clone())),
                        TrackRowAction::Dislike => intents.push(UiIntent::ToggleDislikeTrack(track.clone())),
                        TrackRowAction::OpenMenu(anchor) => intents.push(UiIntent::OpenTrackMenu {
                            track: track.clone(),
                            anchor,
                        }),
                        TrackRowAction::DeleteOffline => {}
                    }
                }
            }
            ui.add_space(22.0);
        }

        if !results.artists.is_empty() {
            ui.label(RichText::new("Artists").size(20.0).strong());
            ui.add_space(10.0);
            let horiz_intent = ui.input(|i| i.modifiers.shift || i.smooth_scroll_delta.x.abs() > 0.1);
            ScrollArea::horizontal()
                .id_salt("search_artists")
                .drag_to_scroll(false)
                .enable_scrolling(horiz_intent)
                .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for item in &results.artists {
                        render_ytm_shelf_item(ui, item, accent, v.images, intents);
                        ui.add_space(16.0);
                    }
                });
            });
            ui.add_space(22.0);
        }

        if !results.albums.is_empty() {
            ui.label(RichText::new("Albums").size(20.0).strong());
            ui.add_space(10.0);
            let horiz_intent = ui.input(|i| i.modifiers.shift || i.smooth_scroll_delta.x.abs() > 0.1);
            ScrollArea::horizontal()
                .id_salt("search_albums")
                .drag_to_scroll(false)
                .enable_scrolling(horiz_intent)
                .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for item in &results.albums {
                        render_ytm_shelf_item(ui, item, accent, v.images, intents);
                        ui.add_space(16.0);
                    }
                });
            });
            ui.add_space(22.0);
        }

        if !results.playlists.is_empty() {
            ui.label(RichText::new("Community playlists").size(20.0).strong());
            ui.add_space(10.0);
            let horiz_intent = ui.input(|i| i.modifiers.shift || i.smooth_scroll_delta.x.abs() > 0.1);
            ScrollArea::horizontal()
                .id_salt("search_playlists")
                .drag_to_scroll(false)
                .enable_scrolling(horiz_intent)
                .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for item in &results.playlists {
                        render_ytm_shelf_item(ui, item, accent, v.images, intents);
                        ui.add_space(16.0);
                    }
                });
            });
        }

        if results.top_result.is_none()
            && results.tracks.is_empty()
            && results.artists.is_empty()
            && results.albums.is_empty()
            && results.playlists.is_empty()
        {
            ui.label(
                RichText::new(format!("No results found for \"{}\"", results.query))
                    .color(TEXT_SECONDARY),
            );
        }
    });
}

/// Iconic purple-to-pink gradient "Liked Music" card matching desktop `music.youtube.com/library` 1:1.
fn render_liked_music_card(ui: &mut Ui) -> bool {
    let art_size = 176.0_f32;
    let card_size = Vec2::new(art_size, art_size + 68.0);
    let mut clicked = false;

    ui.allocate_ui_with_layout(
        card_size,
        egui::Layout::top_down(egui::Align::LEFT),
        |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let (rect, art_resp) =
                ui.allocate_exact_size(Vec2::splat(art_size), Sense::click());
            let p = ui.painter();

            // Smooth diagonal purple-blue to magenta-pink gradient (exact YTM Liked Music tile!)
            let strips = 18usize;
            for i in 0..strips {
                let t = i as f32 / (strips - 1) as f32;
                let r = (106.0 + t * 124.0) as u8;
                let g = (94.0 + t * 12.0) as u8;
                let b = (242.0 - t * 44.0) as u8;
                let y0 = rect.top() + (i as f32 / strips as f32) * rect.height();
                let y1 = rect.top() + ((i + 1) as f32 / strips as f32) * rect.height() + 0.5;
                let strip_r = egui::Rect::from_min_max(
                    pos2(rect.left(), y0),
                    pos2(rect.right(), y1.min(rect.bottom())),
                );
                let cr = if i == 0 {
                    CornerRadius {
                        nw: 10,
                        ne: 10,
                        sw: 0,
                        se: 0,
                    }
                } else if i + 1 == strips {
                    CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: 10,
                        se: 10,
                    }
                } else {
                    CornerRadius::ZERO
                };
                p.rect_filled(strip_r, cr, Color32::from_rgb(r, g, b));
            }
            if art_resp.hovered() {
                p.rect_filled(
                    rect,
                    CornerRadius::same(10),
                    Color32::from_rgba_premultiplied(0, 0, 0, 35),
                );
            }

            // Bold solid white thumbs-up icon centered inside the gradient card
            let c = rect.center();
            // Wrist cuff on the left
            p.rect_filled(
                egui::Rect::from_min_max(
                    pos2(c.x - 32.0, c.y - 4.0),
                    pos2(c.x - 19.0, c.y + 28.0),
                ),
                CornerRadius::same(3),
                Color32::WHITE,
            );
            // Palm + fingers block
            p.rect_filled(
                egui::Rect::from_min_max(
                    pos2(c.x - 13.0, c.y - 6.0),
                    pos2(c.x + 28.0, c.y + 28.0),
                ),
                CornerRadius::same(9),
                Color32::WHITE,
            );
            // Raised thumb polygon rising cleanly from palm
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x - 13.0, c.y - 4.0),
                    pos2(c.x + 1.0, c.y - 31.0),
                    pos2(c.x + 11.0, c.y - 29.0),
                    pos2(c.x + 11.0, c.y - 4.0),
                ],
                Color32::WHITE,
                Stroke::NONE,
            ));
            p.circle_filled(pos2(c.x + 6.0, c.y - 27.0), 5.5, Color32::WHITE);

            ui.add_space(6.0);
            ui.set_max_width(art_size);
            let title_resp = ui.add(
                egui::Label::new(
                    RichText::new("Liked Music")
                        .size(13.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                )
                .sense(Sense::click()),
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (pr, _) = ui.allocate_exact_size(Vec2::new(12.0, 16.0), Sense::hover());
                paint_icon(ui.painter(), pr.center(), 10.5, Icon::Pin, TEXT_SECONDARY);
                ui.label(RichText::new("Auto playlist").size(12.5).color(TEXT_SECONDARY));
            });

            if art_resp.clicked() || title_resp.clicked() {
                clicked = true;
            }
        },
    );

    clicked
}

fn sort_library_items(items: &mut Vec<ShelfItem>, sort: LibrarySort) {
    match sort {
        LibrarySort::RecentlyPlayed => {}
        LibrarySort::AToZ => {
            items.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
        }
        LibrarySort::ZToA => {
            items.sort_by(|a, b| b.title.to_lowercase().cmp(&a.title.to_lowercase()));
        }
    }
}

fn is_liked_music_item(item: &ShelfItem) -> bool {
    if item.title.eq_ignore_ascii_case("Liked Music") {
        return true;
    }
    matches!(&item.kind, ShelfItemKind::Playlist { browse_id, .. } if browse_id == "VLLM" || browse_id == "LM")
}

fn is_profile_item(item: &ShelfItem) -> bool {
    let sub = item.subtitle.to_lowercase();
    sub.starts_with("profile") || sub.contains("• @")
}

pub fn render_library(ui: &mut Ui, v: &mut ViewCtx<'_>, intents: &mut Vec<UiIntent>) {
    let accent = accent_color(v.settings.accent);

    if v.settings.account_info.is_none() || v.session_expired {
        ui.add_space(44.0);
        ui.vertical_centered(|ui| {
            let heading = if v.session_expired {
                "Your YouTube Music session expired"
            } else {
                "Enjoy your favorite music"
            };
            let sub = if v.session_expired {
                "Sign in again to restore your playlists, Liked Music, and listening history."
            } else {
                "Sign in to access your Liked Music, playlists, and listening history."
            };
            ui.label(RichText::new(heading).size(24.0).strong().color(TEXT_PRIMARY));
            ui.add_space(6.0);
            ui.label(RichText::new(sub).size(14.0).color(TEXT_SECONDARY));
            ui.add_space(18.0);
            if v.auth_busy {
                ui.horizontal(|ui| {
                    skeleton_rect(ui, Vec2::new(156.0, 14.0), 7, 0.0);
                    ui.add_space(10.0);
                    if ytm_outline_pill_btn(ui, "Cancel").clicked() {
                        intents.push(UiIntent::CancelGoogleSignIn);
                    }
                });
            } else if ytm_white_pill_btn(ui, "Sign in").clicked() {
                intents.push(UiIntent::StartGoogleSignIn);
            }
        });
        return;
    }

    // 1. Top `LIBRARY  |  DOWNLOADS` underline tab bar + History & Refresh buttons (exact desktop YTM!)
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 28.0;
        let lib_active = *v.library_subtab != LibrarySubTab::History;
        let (lib_rect, lib_resp) = ui.allocate_exact_size(Vec2::new(66.0, 34.0), Sense::click());
        ui.painter().text(
            lib_rect.center(),
            egui::Align2::CENTER_CENTER,
            "LIBRARY",
            egui::FontId::proportional(13.0),
            if lib_active { TEXT_PRIMARY } else { TEXT_SECONDARY },
        );
        if lib_active {
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    pos2(lib_rect.left(), lib_rect.bottom() - 2.0),
                    pos2(lib_rect.right(), lib_rect.bottom()),
                ),
                CornerRadius::ZERO,
                Color32::WHITE,
            );
        }
        if lib_resp.clicked() {
            *v.library_subtab = LibrarySubTab::All;
        }

        let (dl_rect, dl_resp) = ui.allocate_exact_size(Vec2::new(88.0, 34.0), Sense::click());
        ui.painter().text(
            dl_rect.center(),
            egui::Align2::CENTER_CENTER,
            "DOWNLOADS",
            egui::FontId::proportional(13.0),
            if dl_resp.hovered() {
                TEXT_PRIMARY
            } else {
                TEXT_SECONDARY
            },
        );
        if dl_resp.clicked() {
            intents.push(UiIntent::GoToTab(NavTab::Downloads));
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !v.settings.offline_mode
                && icon_button(
                    ui,
                    Icon::Refresh,
                    15.0,
                    32.0,
                    TEXT_SECONDARY,
                    Color32::WHITE,
                    "Refresh Library",
                )
                .clicked()
            {
                intents.push(UiIntent::RefreshLibrary);
            }
            let hist_active = *v.library_subtab == LibrarySubTab::History;
            if icon_button(
                ui,
                Icon::History,
                16.0,
                32.0,
                if hist_active { Color32::WHITE } else { TEXT_SECONDARY },
                Color32::WHITE,
                "Listening history",
            )
            .clicked()
            {
                *v.library_subtab = if hist_active {
                    LibrarySubTab::All
                } else {
                    LibrarySubTab::History
                };
            }
        });
    });

    // Subtle full-width separator hairline below LIBRARY | DOWNLOADS tabs
    let div_y = ui.cursor().min.y;
    let div_rect = egui::Rect::from_min_size(pos2(ui.min_rect().left(), div_y), Vec2::new(ui.available_width(), 1.0));
    ui.painter().rect_filled(div_rect, CornerRadius::ZERO, Color32::from_rgb(32, 32, 32));
    ui.add_space(16.0);

    // 2. Toggleable filter chips (`Playlists | Songs | Albums | Artists | Profiles | Podcasts`)
    //    + right-aligned `Recently played ⌄` sort dropdown pill!
    let mut sort_btn_rect = egui::Rect::NOTHING;
    ui.horizontal(|ui| {
        for (sub, label) in [
            (LibrarySubTab::Playlists, "Playlists"),
            (LibrarySubTab::Liked, "Songs"),
            (LibrarySubTab::Albums, "Albums"),
            (LibrarySubTab::Artists, "Artists"),
            (LibrarySubTab::Profiles, "Profiles"),
            (LibrarySubTab::Podcasts, "Podcasts"),
        ] {
            let sel = *v.library_subtab == sub;
            if ytm_filter_chip(ui, label, sel).clicked() {
                *v.library_subtab = if sel { LibrarySubTab::All } else { sub };
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let sort_pill = egui::Button::new(
                RichText::new(format!("{}  ⌄", v.library_sort.label()))
                    .size(13.0)
                    .color(TEXT_PRIMARY),
            )
            .fill(Color32::from_rgb(30, 30, 30))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(56, 56, 56)))
            .corner_radius(CornerRadius::same(18))
            .min_size(Vec2::new(132.0, 34.0));
            let sresp = ui.add(sort_pill);
            sort_btn_rect = sresp.rect;
            if sresp.clicked() {
                *v.library_sort_menu_open = !*v.library_sort_menu_open;
            }
        });
    });

    // Floating `Recently played` / `A to Z` / `Z to A` sort menu
    if *v.library_sort_menu_open && sort_btn_rect != egui::Rect::NOTHING {
        let menu_w = 176.0_f32;
        let menu_pos = pos2((sort_btn_rect.right() - menu_w).max(8.0), sort_btn_rect.bottom() + 6.0);
        let area_resp = egui::Area::new(egui::Id::new("library_sort_dropdown"))
            .order(egui::Order::Foreground)
            .fixed_pos(menu_pos)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(Color32::from_rgb(33, 33, 33))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(58, 58, 58)))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(0, 6))
                    .show(ui, |ui| {
                        ui.set_width(menu_w);
                        for opt in [
                            LibrarySort::RecentlyPlayed,
                            LibrarySort::AToZ,
                            LibrarySort::ZToA,
                        ] {
                            let active = *v.library_sort == opt;
                            let (r, resp) =
                                ui.allocate_exact_size(Vec2::new(menu_w, 38.0), Sense::click());
                            if resp.hovered() || active {
                                ui.painter().rect_filled(
                                    r,
                                    CornerRadius::ZERO,
                                    if resp.hovered() {
                                        Color32::from_rgb(52, 52, 52)
                                    } else {
                                        Color32::from_rgb(42, 42, 42)
                                    },
                                );
                            }
                            ui.painter().text(
                                pos2(r.left() + 16.0, r.center().y),
                                egui::Align2::LEFT_CENTER,
                                opt.label(),
                                egui::FontId::proportional(13.5),
                                if active { Color32::WHITE } else { TEXT_PRIMARY },
                            );
                            if resp.clicked() {
                                *v.library_sort = opt;
                                *v.library_sort_menu_open = false;
                            }
                        }
                    });
            });
        if ui.input(|i| i.pointer.any_pressed()) {
            if let Some(ppos) = ui.input(|i| i.pointer.interact_pos()) {
                if !area_resp.response.rect.contains(ppos) && !sort_btn_rect.contains(ppos) {
                    *v.library_sort_menu_open = false;
                }
            }
        }
    }

    ui.add_space(20.0);

    if v.library_loading {
        ScrollArea::vertical().drag_to_scroll(false)
            .id_salt("library_skeleton_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| match *v.library_subtab {
                LibrarySubTab::Liked | LibrarySubTab::History => {
                    render_skeleton_track_rows(ui, 10, v.settings.compact_mode);
                }
                _ => render_skeleton_card_grid(ui, 12),
            });
        return;
    }

    match *v.library_subtab {
        LibrarySubTab::All => {
            // Combined desktop YTM Library grid: Liked Music gradient tile + landing items (Playlists, Albums, circular Artists & Profiles!)
            let mut items: Vec<ShelfItem> = if !v.library_data.landing_items.is_empty() {
                v.library_data
                    .landing_items
                    .iter()
                    .filter(|it| !is_liked_music_item(it))
                    .cloned()
                    .collect()
            } else {
                let mut merged = Vec::new();
                for it in &v.library_data.playlists {
                    if !is_liked_music_item(it) {
                        merged.push(it.clone());
                    }
                }
                merged.extend(v.library_data.albums.iter().cloned());
                merged.extend(v.library_data.artists.iter().cloned());
                merged
            };
            sort_library_items(&mut items, *v.library_sort);

            ScrollArea::vertical().drag_to_scroll(false)
                .id_salt("library_all_grid_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(16.0, 22.0);
                        if render_liked_music_card(ui) {
                            *v.library_subtab = LibrarySubTab::Liked;
                        }
                        for item in &items {
                            render_ytm_shelf_item(ui, item, accent, v.images, intents);
                        }
                    });
                });
        }
        LibrarySubTab::Playlists => {
            let mut items: Vec<ShelfItem> = v
                .library_data
                .playlists
                .iter()
                .filter(|it| !is_liked_music_item(it))
                .cloned()
                .collect();
            sort_library_items(&mut items, *v.library_sort);

            ScrollArea::vertical().drag_to_scroll(false)
                .id_salt("library_playlists_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(16.0, 22.0);
                        if render_liked_music_card(ui) {
                            *v.library_subtab = LibrarySubTab::Liked;
                        }
                        for item in &items {
                            render_ytm_shelf_item(ui, item, accent, v.images, intents);
                        }
                    });
                });
        }
        LibrarySubTab::Albums => {
            let mut items: Vec<ShelfItem> = if !v.library_data.albums.is_empty() {
                v.library_data.albums.clone()
            } else {
                v.library_data
                    .landing_items
                    .iter()
                    .filter(|it| matches!(it.kind, ShelfItemKind::Album { .. }))
                    .cloned()
                    .collect()
            };
            sort_library_items(&mut items, *v.library_sort);

            if items.is_empty() {
                ui.label(
                    RichText::new("No saved albums in your library yet.")
                        .size(14.0)
                        .color(TEXT_SECONDARY),
                );
            } else {
                ScrollArea::vertical().drag_to_scroll(false)
                    .id_salt("library_albums_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(16.0, 22.0);
                            for item in &items {
                                render_ytm_shelf_item(ui, item, accent, v.images, intents);
                            }
                        });
                    });
            }
        }
        LibrarySubTab::Artists => {
            let mut seen = std::collections::HashSet::new();
            let mut items = Vec::new();
            for it in v
                .library_data
                .artists
                .iter()
                .chain(v.library_data.landing_items.iter())
            {
                if (it.is_circle || matches!(it.kind, ShelfItemKind::Artist { .. }))
                    && !is_profile_item(it)
                    && seen.insert(it.title.to_lowercase())
                {
                    let mut c = it.clone();
                    c.is_circle = true;
                    items.push(c);
                }
            }
            sort_library_items(&mut items, *v.library_sort);

            if items.is_empty() {
                ui.label(
                    RichText::new("No artists in your library yet.")
                        .size(14.0)
                        .color(TEXT_SECONDARY),
                );
            } else {
                ScrollArea::vertical().drag_to_scroll(false)
                    .id_salt("library_artists_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(16.0, 22.0);
                            for item in &items {
                                render_ytm_shelf_item(ui, item, accent, v.images, intents);
                            }
                        });
                    });
            }
        }
        LibrarySubTab::Profiles => {
            let mut seen = std::collections::HashSet::new();
            let mut items = Vec::new();
            for it in v
                .library_data
                .landing_items
                .iter()
                .chain(v.library_data.artists.iter())
            {
                if is_profile_item(it) && seen.insert(it.title.to_lowercase()) {
                    let mut c = it.clone();
                    c.is_circle = true;
                    items.push(c);
                }
            }
            sort_library_items(&mut items, *v.library_sort);

            if items.is_empty() {
                ui.label(
                    RichText::new("No followed profiles in your library yet.")
                        .size(14.0)
                        .color(TEXT_SECONDARY),
                );
            } else {
                ScrollArea::vertical().drag_to_scroll(false)
                    .id_salt("library_profiles_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(16.0, 22.0);
                            for item in &items {
                                render_ytm_shelf_item(ui, item, accent, v.images, intents);
                            }
                        });
                    });
            }
        }
        LibrarySubTab::Podcasts => {
            let mut items: Vec<ShelfItem> = v
                .library_data
                .landing_items
                .iter()
                .filter(|it| it.subtitle.to_lowercase().contains("podcast"))
                .cloned()
                .collect();
            sort_library_items(&mut items, *v.library_sort);

            if items.is_empty() {
                ui.label(
                    RichText::new("No saved podcasts in your library yet.")
                        .size(14.0)
                        .color(TEXT_SECONDARY),
                );
            } else {
                ScrollArea::vertical().drag_to_scroll(false)
                    .id_salt("library_podcasts_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(16.0, 22.0);
                            for item in &items {
                                render_ytm_shelf_item(ui, item, accent, v.images, intents);
                            }
                        });
                    });
            }
        }
        LibrarySubTab::Liked => {
            let mut tracks = v.library_data.liked_tracks.clone();
            match *v.library_sort {
                LibrarySort::RecentlyPlayed => {}
                LibrarySort::AToZ => {
                    tracks.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
                }
                LibrarySort::ZToA => {
                    tracks.sort_by(|a, b| b.title.to_lowercase().cmp(&a.title.to_lowercase()));
                }
            }
            if !tracks.is_empty() {
                ui.horizontal(|ui| {
                    if ytm_white_pill_btn(ui, "Play all").clicked() {
                        intents.push(UiIntent::PlayList {
                            tracks: tracks.clone(),
                            start_index: 0,
                            shuffle: false,
                        });
                    }
                    if ytm_outline_pill_btn(ui, "Shuffle").clicked() {
                        intents.push(UiIntent::PlayList {
                            tracks: tracks.clone(),
                            start_index: 0,
                            shuffle: true,
                        });
                    }
                    if !v.settings.offline_mode && ytm_outline_pill_btn(ui, "Download all").clicked()
                    {
                        intents.push(UiIntent::DownloadMany(tracks.clone()));
                    }
                });
                ui.add_space(12.0);
            }
            let row_h = if v.settings.compact_mode { 46.0 } else { 58.0 };
            ScrollArea::vertical().drag_to_scroll(false)
                .id_salt("liked_rows_scroll")
                .auto_shrink([false, false])
                .show_rows(ui, row_h, tracks.len(), |ui, row_range| {
                    for i in row_range {
                        let track = &tracks[i];
                        let is_cur = v
                            .current_track
                            .map(|c| c.video_id == track.video_id)
                            .unwrap_or(false);
                        let is_dl = v.offline.is_downloaded(&track.video_id);
                        let dl_st = v.offline.download_status(&track.video_id);
                        if let Some(act) = render_track_row(
                            ui,
                            Some(i),
                            track,
                            is_cur,
                            is_dl,
                            dl_st.as_ref(),
                            v.settings.compact_mode,
                            v.settings.offline_mode,
                            false,
                            accent,
                            v.images,
                        ) {
                            match act {
                                TrackRowAction::Play => intents.push(UiIntent::PlayList {
                                    tracks: tracks.clone(),
                                    start_index: i,
                                    shuffle: false,
                                }),
                                TrackRowAction::AddToQueue => {
                                    intents.push(UiIntent::AddToQueue(track.clone()))
                                }
                                TrackRowAction::Download => {
                                    intents.push(UiIntent::DownloadTrack(track.clone()))
                                }
                                TrackRowAction::Like => {
                                    intents.push(UiIntent::ToggleLikeTrack(track.clone()))
                                }
                                TrackRowAction::Dislike => {
                                    intents.push(UiIntent::ToggleDislikeTrack(track.clone()))
                                }
                                TrackRowAction::OpenMenu(anchor) => {
                                    intents.push(UiIntent::OpenTrackMenu {
                                        track: track.clone(),
                                        anchor,
                                    })
                                }
                                TrackRowAction::DeleteOffline => {}
                            }
                        }
                    }
                });
        }
        LibrarySubTab::History => {
            ui.label(
                RichText::new("Listening history")
                    .size(20.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(10.0);
            let row_h = if v.settings.compact_mode { 46.0 } else { 58.0 };
            ScrollArea::vertical().drag_to_scroll(false)
                .id_salt("history_rows_scroll")
                .auto_shrink([false, false])
                .show_rows(ui, row_h, v.library_data.history_tracks.len(), |ui, row_range| {
                    for i in row_range {
                        let track = &v.library_data.history_tracks[i];
                        let is_cur = v
                            .current_track
                            .map(|c| c.video_id == track.video_id)
                            .unwrap_or(false);
                        let is_dl = v.offline.is_downloaded(&track.video_id);
                        let dl_st = v.offline.download_status(&track.video_id);
                        if let Some(act) = render_track_row(
                            ui,
                            Some(i),
                            track,
                            is_cur,
                            is_dl,
                            dl_st.as_ref(),
                            v.settings.compact_mode,
                            v.settings.offline_mode,
                            false,
                            accent,
                            v.images,
                        ) {
                            match act {
                                TrackRowAction::Play => intents.push(UiIntent::PlayTrack {
                                    track: track.clone(),
                                    start_radio: true,
                                }),
                                TrackRowAction::AddToQueue => {
                                    intents.push(UiIntent::AddToQueue(track.clone()))
                                }
                                TrackRowAction::Download => {
                                    intents.push(UiIntent::DownloadTrack(track.clone()))
                                }
                                TrackRowAction::Like => {
                                    intents.push(UiIntent::ToggleLikeTrack(track.clone()))
                                }
                                TrackRowAction::Dislike => {
                                    intents.push(UiIntent::ToggleDislikeTrack(track.clone()))
                                }
                                TrackRowAction::OpenMenu(anchor) => {
                                    intents.push(UiIntent::OpenTrackMenu {
                                        track: track.clone(),
                                        anchor,
                                    })
                                }
                                TrackRowAction::DeleteOffline => {}
                            }
                        }
                    }
                });
        }
    }
}

pub fn render_downloads(ui: &mut Ui, v: &mut ViewCtx<'_>, intents: &mut Vec<UiIntent>) {
    let accent = accent_color(v.settings.accent);
    let all_tracks = v.offline.list_tracks();
    let all_playlists = v.offline.list_playlists();
    let total_bytes = v.offline.total_storage_bytes();
    let active_dls = v.offline.active_download_count();

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new("Downloads").size(26.0).strong().color(TEXT_PRIMARY));
            let mut parts = Vec::new();
            if !all_playlists.is_empty() {
                let pl_word = if all_playlists.len() == 1 { "playlist" } else { "playlists" };
                parts.push(format!("{} {pl_word}", all_playlists.len()));
            }
            let song_word = if all_tracks.len() == 1 { "song" } else { "songs" };
            parts.push(format!("{} {song_word}", all_tracks.len()));
            parts.push(format_bytes(total_bytes));
            if active_dls > 0 {
                parts.push(format!("{active_dls} downloading"));
            }
            ui.label(RichText::new(parts.join("  •  ")).size(13.0).color(TEXT_SECONDARY));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(ui, Icon::Folder, 16.0, 32.0, TEXT_SECONDARY, Color32::WHITE, "Open downloads folder").clicked() {
                open_in_shell(&v.offline.download_dir().to_string_lossy());
            }
            if icon_button(ui, Icon::Refresh, 15.0, 32.0, TEXT_SECONDARY, Color32::WHITE, "Rescan folder").clicked() {
                intents.push(UiIntent::RescanDownloads);
            }
            let mut off = v.settings.offline_mode;
            if ui.checkbox(&mut off, "Offline mode").changed() {
                intents.push(UiIntent::ToggleOfflineMode(off));
            }
        });
    });

    ui.add_space(12.0);
    // Filter chips (All | Playlists | Songs) matching desktop YTM Library chips
    ui.horizontal(|ui| {
        for (sub, label) in [
            (DownloadsSubTab::All, "All"),
            (DownloadsSubTab::Playlists, "Playlists"),
            (DownloadsSubTab::Songs, "Songs"),
        ] {
            let sel = *v.downloads_subtab == sub;
            if ytm_filter_chip(ui, label, sel).clicked() {
                *v.downloads_subtab = sub;
            }
        }
    });

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if !all_tracks.is_empty() {
            if ytm_white_pill_btn(ui, "Play all").clicked() {
                intents.push(UiIntent::PlayList {
                    tracks: all_tracks.clone(),
                    start_index: 0,
                    shuffle: false,
                });
            }
            if ytm_outline_pill_btn(ui, "Shuffle").clicked() {
                intents.push(UiIntent::PlayList {
                    tracks: all_tracks.clone(),
                    start_index: 0,
                    shuffle: true,
                });
            }
            ui.add_space(10.0);
        }
        ui.add_sized(
            [240.0, 32.0],
            egui::TextEdit::singleline(v.download_filter)
                .hint_text("Filter downloads..."),
        );
    });

    ui.add_space(14.0);

    let q = v.download_filter.trim().to_ascii_lowercase();
    let filtered_playlists: Vec<_> = all_playlists
        .into_iter()
        .filter(|p| q.is_empty() || p.title.to_ascii_lowercase().contains(&q))
        .collect();
    let filtered: Vec<Track> = all_tracks
        .into_iter()
        .filter(|t| {
            q.is_empty()
                || t.title.to_ascii_lowercase().contains(&q)
                || t.artist_display().to_ascii_lowercase().contains(&q)
        })
        .collect();

    let show_playlists = matches!(*v.downloads_subtab, DownloadsSubTab::All | DownloadsSubTab::Playlists);
    let show_songs = matches!(*v.downloads_subtab, DownloadsSubTab::All | DownloadsSubTab::Songs);

    let is_empty = (!show_playlists || filtered_playlists.is_empty())
        && (!show_songs || filtered.is_empty());

    if is_empty {
        ui.add_space(28.0);
        ui.vertical_centered(|ui| {
            let title = if *v.downloads_subtab == DownloadsSubTab::Playlists {
                "No downloaded playlists"
            } else {
                "No downloaded songs"
            };
            ui.label(RichText::new(title).size(18.0).strong());
            ui.add_space(4.0);
            ui.label(
                RichText::new("Download songs or playlists to listen offline.")
                    .size(13.5)
                    .color(TEXT_SECONDARY),
            );
        });
        return;
    }

    // Downloaded Playlists section (cards matching desktop YTM Library Playlists grid!)
    if show_playlists && !filtered_playlists.is_empty() {
        if *v.downloads_subtab == DownloadsSubTab::All {
            ui.label(RichText::new("Playlists").size(18.0).strong().color(TEXT_PRIMARY));
            ui.add_space(10.0);
        }
        let pl_area_max_h = if *v.downloads_subtab == DownloadsSubTab::All && !filtered.is_empty() {
            240.0
        } else {
            ui.available_height()
        };
        ScrollArea::vertical().drag_to_scroll(false)
            .id_salt("downloads_playlists_scroll")
            .max_height(pl_area_max_h)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(16.0, 18.0);
                    for pl in &filtered_playlists {
                        let card_w = 160.0_f32;
                        let dl_n = v.offline.downloaded_track_count_for_playlist(pl);
                        let total_n = pl.track_video_ids.len();
                        let sub = if dl_n < total_n {
                            format!("{dl_n}/{total_n} downloaded")
                        } else if dl_n == 1 {
                            "Playlist  •  1 song".to_string()
                        } else {
                            format!("Playlist  •  {dl_n} songs")
                        };

                        ui.allocate_ui_with_layout(
                            Vec2::new(card_w, card_w + 54.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                let tex = v.images.get_or_load(
                                    pl.local_thumb_path.as_deref(),
                                    pl.thumbnail_url.as_deref(),
                                );
                                let art_resp = draw_thumb(
                                    ui,
                                    tex.as_ref(),
                                    Vec2::splat(card_w),
                                    10,
                                    accent,
                                    false,
                                );
                                let hovered = art_resp.hovered()
                                    || ui.rect_contains_pointer(art_resp.rect);

                                let mut play_clicked = false;
                                let mut del_clicked = false;
                                if hovered {
                                    ui.painter().rect_filled(
                                        art_resp.rect,
                                        CornerRadius::same(10),
                                        Color32::from_rgba_premultiplied(0, 0, 0, 105),
                                    );
                                    // Bottom-right Play circle
                                    let play_c = pos2(
                                        art_resp.rect.right() - 26.0,
                                        art_resp.rect.bottom() - 26.0,
                                    );
                                    let play_r = egui::Rect::from_center_size(play_c, Vec2::splat(36.0));
                                    let pr = ui.interact(
                                        play_r,
                                        ui.id().with(("dl_pl_play", &pl.browse_id)),
                                        Sense::click(),
                                    );
                                    ui.painter().circle_filled(
                                        play_c,
                                        18.0,
                                        if pr.hovered() {
                                            Color32::WHITE
                                        } else {
                                            Color32::from_rgba_premultiplied(20, 20, 20, 220)
                                        },
                                    );
                                    paint_icon(
                                        ui.painter(),
                                        play_c,
                                        14.0,
                                        Icon::Play,
                                        if pr.hovered() { Color32::BLACK } else { Color32::WHITE },
                                    );
                                    if pr.clicked() {
                                        play_clicked = true;
                                    }

                                    // Top-right remove playlist button
                                    let del_c = pos2(
                                        art_resp.rect.right() - 18.0,
                                        art_resp.rect.top() + 18.0,
                                    );
                                    let del_r = egui::Rect::from_center_size(del_c, Vec2::splat(26.0));
                                    let dr = ui.interact(
                                        del_r,
                                        ui.id().with(("dl_pl_del", &pl.browse_id)),
                                        Sense::click(),
                                    );
                                    ui.painter().circle_filled(
                                        del_c,
                                        13.0,
                                        Color32::from_rgba_premultiplied(20, 20, 20, 210),
                                    );
                                    paint_icon(
                                        ui.painter(),
                                        del_c,
                                        12.0,
                                        Icon::Trash,
                                        if dr.hovered() { Color32::WHITE } else { TEXT_SECONDARY },
                                    );
                                    if dr.clicked() {
                                        del_clicked = true;
                                    }
                                }

                                ui.add_space(6.0);
                                let title_resp = ui.add(
                                    egui::Label::new(
                                        RichText::new(&pl.title)
                                            .size(13.5)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    )
                                    .truncate()
                                    .sense(Sense::click()),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(sub).size(12.0).color(TEXT_SECONDARY),
                                    )
                                    .truncate(),
                                );

                                if del_clicked {
                                    intents.push(UiIntent::DeleteOfflinePlaylist(pl.browse_id.clone()));
                                } else if play_clicked {
                                    if let Some(detail) = v.offline.get_offline_playlist_detail(&pl.browse_id) {
                                        if !detail.tracks.is_empty() {
                                            intents.push(UiIntent::PlayList {
                                                tracks: detail.tracks,
                                                start_index: 0,
                                                shuffle: false,
                                            });
                                        }
                                    }
                                } else if art_resp.clicked() || title_resp.clicked() {
                                    intents.push(UiIntent::OpenOfflinePlaylist(pl.browse_id.clone()));
                                }
                            },
                        );
                    }
                });
            });

        if show_songs && !filtered.is_empty() {
            ui.add_space(16.0);
            ui.label(RichText::new("Songs").size(18.0).strong().color(TEXT_PRIMARY));
            ui.add_space(8.0);
        }
    }

    if show_songs && !filtered.is_empty() {
        let row_h = if v.settings.compact_mode { 46.0 } else { 58.0 };
        ScrollArea::vertical().drag_to_scroll(false)
            .id_salt("downloads_rows_scroll")
            .auto_shrink([false, false])
            .show_rows(ui, row_h, filtered.len(), |ui, row_range| {
                for i in row_range {
                    let track = &filtered[i];
                    let is_cur = v.current_track.map(|c| c.video_id == track.video_id).unwrap_or(false);
                    if let Some(act) = render_track_row(
                        ui,
                        Some(i),
                        track,
                        is_cur,
                        true,
                        None,
                        v.settings.compact_mode,
                        v.settings.offline_mode,
                        true,
                        accent,
                        v.images,
                    ) {
                        match act {
                            TrackRowAction::Play => intents.push(UiIntent::PlayList {
                                tracks: filtered.clone(),
                                start_index: i,
                                shuffle: false,
                            }),
                            TrackRowAction::AddToQueue => intents.push(UiIntent::AddToQueue(track.clone())),
                            TrackRowAction::DeleteOffline => intents.push(UiIntent::DeleteOffline(track.video_id.clone())),
                            TrackRowAction::Like => intents.push(UiIntent::ToggleLikeTrack(track.clone())),
                            TrackRowAction::Dislike => intents.push(UiIntent::ToggleDislikeTrack(track.clone())),
                            TrackRowAction::OpenMenu(anchor) => intents.push(UiIntent::OpenTrackMenu {
                                track: track.clone(),
                                anchor,
                            }),
                            TrackRowAction::Download => {}
                        }
                    }
                }
            });
    }
}

pub fn render_playlist(ui: &mut Ui, v: &mut ViewCtx<'_>, intents: &mut Vec<UiIntent>) {
    let accent = accent_color(v.settings.accent);
    if v.playlist_loading {
        render_skeleton_playlist_view(ui, v.settings.compact_mode);
        return;
    }

    let Some(detail) = v.playlist_detail else {
        return;
    };

    // Paint the actual blurred playlist/album cover art across the hero background (exact YTM web!)
    let full_rect = ui.max_rect();
    if let Some(bd) = v
        .images
        .get_blurred_backdrop(detail.local_thumb_path.as_deref(), detail.thumbnail_url.as_deref())
    {
        // Exact continuous total backdrop height (64px top bar + rest of viewport hero) for 0px UV seam!
        let total_h = v.backdrop_total_h;
        let bd_rect = egui::Rect::from_min_size(
            egui::pos2(full_rect.left() - 32.0, full_rect.top() - 20.0),
            Vec2::new(full_rect.width() + 64.0, (total_h - 64.0).max(200.0)),
        );
        paint_blurred_cover_backdrop(ui.painter(), bd_rect, &bd, 64.0 / total_h, 1.0);
    }

    // Compute total runtime ("8 tracks • 26 minutes") just like YTM desktop
    let total_secs: u64 = detail
        .tracks
        .iter()
        .filter_map(|t| t.duration_secs)
        .sum();
    let total_mins = total_secs / 60;
    let stats_line = if total_mins >= 60 {
        format!(
            "{} tracks  •  {} hr {} min",
            detail.tracks.len(),
            total_mins / 60,
            total_mins % 60
        )
    } else if total_mins > 0 {
        format!("{} tracks  •  {} minutes", detail.tracks.len(), total_mins)
    } else {
        format!("{} tracks", detail.tracks.len())
    };

    let avail_w = ui.available_width();
    let left_col_w = (avail_w * 0.33).clamp(280.0, 380.0);

    // Exact YouTube Music desktop two-column Playlist/Album layout:
    // Left column: centered cover art + title + creator + metadata + circular Shuffle / Big White Play / Download
    // Right column: scrollable frameless tracklist (no row numbers, clean duration & hover actions)
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(left_col_w, ui.available_height()),
            egui::Layout::top_down(egui::Align::Center),
            |ui| {
                ui.add_space(28.0);
                let art_sz = (left_col_w - 64.0).clamp(210.0, 268.0);
                let tex = v
                    .images
                    .get_or_load_hi_res(detail.local_thumb_path.as_deref(), detail.thumbnail_url.as_deref());
                draw_thumb(ui, tex.as_ref(), Vec2::splat(art_sz), 14, accent, false);

                ui.add_space(18.0);
                ui.label(
                    RichText::new(&detail.title)
                        .size(26.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );

                if let Some(ref artist_name) = detail.artist_name {
                    ui.add_space(8.0);
                    let av_url = detail.artist_avatar_url.as_deref();
                    let est_w = (if av_url.is_some() { 28.0 } else { 0.0 })
                        + (artist_name.chars().count() as f32 * 7.4);
                    ui.horizontal(|ui| {
                        ui.add_space(((left_col_w - est_w) * 0.5).max(0.0));
                        if av_url.is_some() {
                            let av = v.images.get_or_load(None, av_url);
                            draw_thumb(ui, av.as_ref(), Vec2::splat(20.0), 10, accent, false);
                        }
                        let aresp = ui.add(
                            egui::Label::new(
                                RichText::new(artist_name).size(13.5).strong().color(TEXT_PRIMARY),
                            )
                            .sense(Sense::click()),
                        );
                        if aresp.clicked() {
                            if let Some(ref abid) = detail.artist_browse_id {
                                intents.push(UiIntent::OpenBrowse {
                                    browse_id: abid.clone(),
                                });
                            }
                        }
                    });
                } else if let Some(ref acct) = v.settings.account_info {
                    if detail.subtitle.to_ascii_lowercase().contains("playlist") {
                        ui.add_space(8.0);
                        let est_w = 20.0 + 8.0 + (acct.name.chars().count() as f32 * 7.2);
                        ui.horizontal(|ui| {
                            ui.add_space(((left_col_w - est_w) * 0.5).max(0.0));
                            let av = v.images.get_or_load(None, acct.avatar_url.as_deref());
                            draw_thumb(ui, av.as_ref(), Vec2::splat(20.0), 10, accent, false);
                            ui.label(RichText::new(&acct.name).size(13.5).color(TEXT_PRIMARY));
                        });
                    }
                }

                if !detail.subtitle.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(&detail.subtitle).size(13.0).color(TEXT_SECONDARY));
                }
                ui.add_space(2.0);
                ui.label(RichText::new(&stats_line).size(13.0).color(TEXT_SECONDARY));

                ui.add_space(22.0);

                // Authentic desktop YTM action bar:
                // - Album:    [Download 44px]  [BIG WHITE PLAY 60px]  [More ⋮ 44px]
                // - Playlist: [Edit 44px]  [Shuffle 44px]  [BIG WHITE PLAY 60px]  [Share 44px]  [More ⋮ 44px]
                let mut more_btn_rect: Option<egui::Rect> = None;
                if detail.is_album {
                    let total_btn_w = 44.0 + 16.0 + 60.0 + 16.0 + 44.0;
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_col_w.max(total_btn_w), 60.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            let side_pad = ((left_col_w - total_btn_w) * 0.5).max(0.0);
                            ui.add_space(side_pad);

                            if ytm_circle_action_btn(ui, Icon::Downloads, 17.0, 44.0, false, "Download album").clicked() {
                                *v.playlist_menu_open = false;
                                intents.push(UiIntent::DownloadPlaylist(detail.clone()));
                            }
                            ui.add_space(16.0);

                            if ytm_circle_action_btn(ui, Icon::Play, 24.0, 60.0, true, "Play").clicked() {
                                *v.playlist_menu_open = false;
                                if !detail.tracks.is_empty() {
                                    intents.push(UiIntent::PlayList {
                                        tracks: detail.tracks.clone(),
                                        start_index: 0,
                                        shuffle: false,
                                    });
                                }
                            }
                            ui.add_space(16.0);

                            let more_resp = ytm_circle_action_btn(ui, Icon::MoreVert, 17.0, 44.0, false, "More options");
                            more_btn_rect = Some(more_resp.rect);
                            if more_resp.clicked() {
                                *v.playlist_menu_open = !*v.playlist_menu_open;
                            }
                        },
                    );
                } else {
                    let total_btn_w = 44.0 + 12.0 + 44.0 + 14.0 + 60.0 + 14.0 + 44.0 + 12.0 + 44.0;
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_col_w.max(total_btn_w), 60.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            let side_pad = ((left_col_w - total_btn_w) * 0.5).max(0.0);
                            ui.add_space(side_pad);

                            // 1. Edit playlist (pencil) -> opens authentic desktop YTM Edit dialog
                            if ytm_circle_action_btn(ui, Icon::Edit, 17.0, 44.0, false, "Edit playlist").clicked() {
                                *v.playlist_menu_open = false;
                                *v.playlist_share_open = false;
                                *v.playlist_edit_tab = 0;
                                *v.playlist_edit_title = detail.title.clone();
                                *v.playlist_edit_desc = detail.description.clone().unwrap_or_default();
                                let sub_l = detail.subtitle.to_ascii_lowercase();
                                *v.playlist_edit_privacy = if sub_l.contains("private") {
                                    "Private".to_string()
                                } else if sub_l.contains("public") {
                                    "Public".to_string()
                                } else {
                                    "Unlisted".to_string()
                                };
                                *v.playlist_privacy_menu_open = false;
                                *v.playlist_voting_menu_open = false;
                                *v.playlist_edit_open = true;
                            }
                            ui.add_space(12.0);

                            // 2. Shuffle
                            if ytm_circle_action_btn(ui, Icon::Shuffle, 17.0, 44.0, false, "Shuffle").clicked() {
                                *v.playlist_menu_open = false;
                                if !detail.tracks.is_empty() {
                                    intents.push(UiIntent::PlayList {
                                        tracks: detail.tracks.clone(),
                                        start_index: 0,
                                        shuffle: true,
                                    });
                                }
                            }
                            ui.add_space(14.0);

                            // 3. Centerpiece Big White Circular Play button (60px)
                            if ytm_circle_action_btn(ui, Icon::Play, 24.0, 60.0, true, "Play").clicked() {
                                *v.playlist_menu_open = false;
                                if !detail.tracks.is_empty() {
                                    intents.push(UiIntent::PlayList {
                                        tracks: detail.tracks.clone(),
                                        start_index: 0,
                                        shuffle: false,
                                    });
                                }
                            }
                            ui.add_space(14.0);

                            // 4. Share -> opens authentic desktop YTM Share dialog!
                            if ytm_circle_action_btn(ui, Icon::Share, 17.0, 44.0, false, "Share").clicked() {
                                *v.playlist_menu_open = false;
                                *v.playlist_edit_open = false;
                                *v.playlist_share_open = true;
                            }
                            ui.add_space(12.0);

                            // 5. More options (⋮) -> opens the exact 9-item YTM popup menu UPWARD above `⋮`!
                            let more_resp =
                                ytm_circle_action_btn(ui, Icon::MoreVert, 17.0, 44.0, false, "More options");
                            more_btn_rect = Some(more_resp.rect);
                            if more_resp.clicked() {
                                *v.playlist_menu_open = !*v.playlist_menu_open;
                            }
                        },
                    );
                }

                let playlist_share_url = playlist_url_for_browse_id(&detail.browse_id);

                // Floating 9-item YouTube Music playlist `⋮` popup menu — opens UPWARD above `⋮`!
                if *v.playlist_menu_open {
                    if let Some(anchor) = more_btn_rect {
                        let ctx = ui.ctx().clone();
                        let menu_w = 236.0_f32;
                        let menu_h_est = 426.0_f32;
                        let screen_r = ctx.screen_rect();
                        // Align left edge to `⋮` button and open UPWARD cleanly above the 5-button row!
                        let menu_x = anchor
                            .left()
                            .clamp(12.0, (screen_r.right() - menu_w - 12.0).max(12.0));
                        let menu_y = (anchor.top() - menu_h_est - 6.0).max(68.0);
                        let is_pinned = v
                            .settings
                            .pinned_playlists
                            .iter()
                            .any(|id| id == &detail.browse_id);

                        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                            *v.playlist_menu_open = false;
                        } else {
                            let area_resp = egui::Area::new(egui::Id::new("ytm_playlist_more_menu"))
                                .order(egui::Order::Tooltip)
                                .fixed_pos(pos2(menu_x, menu_y))
                                .show(&ctx, |ui| {
                                    Frame::new()
                                        .fill(Color32::from_rgb(33, 33, 33))
                                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(54, 54, 54)))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(6, 8))
                                        .show(ui, |ui| {
                                            ui.set_width(menu_w - 12.0);

                                            if ytm_menu_row(ui, Icon::Search, "Find in playlist").clicked() {
                                                *v.playlist_find_open = true;
                                                *v.playlist_menu_open = false;
                                            }
                                            if ytm_menu_row(ui, Icon::Radio, "Start mix").clicked() {
                                                *v.playlist_menu_open = false;
                                                intents.push(UiIntent::StartPlaylistMix {
                                                    browse_id: detail.browse_id.clone(),
                                                    fallback_seed: detail
                                                        .tracks
                                                        .first()
                                                        .map(|t| t.video_id.clone()),
                                                });
                                            }
                                            if ytm_menu_row(ui, Icon::PlayNext, "Play next").clicked() {
                                                *v.playlist_menu_open = false;
                                                intents.push(UiIntent::PlayNextMany(detail.tracks.clone()));
                                            }
                                            if ytm_menu_row(ui, Icon::QueueAdd, "Add to queue").clicked() {
                                                *v.playlist_menu_open = false;
                                                intents.push(UiIntent::AddManyToQueue(detail.tracks.clone()));
                                            }
                                            if ytm_menu_row(ui, Icon::Downloads, "Download").clicked() {
                                                *v.playlist_menu_open = false;
                                                intents.push(UiIntent::DownloadPlaylist(detail.clone()));
                                            }
                                            if ytm_menu_row(ui, Icon::PlaylistAdd, "Save to playlist").clicked() {
                                                *v.playlist_menu_open = false;
                                                intents.push(UiIntent::SavePlaylistExternal(detail.browse_id.clone()));
                                            }
                                            if ytm_menu_row(ui, Icon::Share, "Share").clicked() {
                                                *v.playlist_menu_open = false;
                                                *v.playlist_share_open = true;
                                            }
                                            if ytm_menu_row(ui, Icon::Trash, "Delete playlist").clicked() {
                                                *v.playlist_menu_open = false;
                                                *v.playlist_confirm_delete = true;
                                            }
                                            let pin_label = if is_pinned {
                                                "Unpin from Listen again"
                                            } else {
                                                "Pin to Listen again"
                                            };
                                            if ytm_menu_row(ui, Icon::Pin, pin_label).clicked() {
                                                *v.playlist_menu_open = false;
                                                intents.push(UiIntent::TogglePinPlaylist(detail.browse_id.clone()));
                                            }
                                        });
                                });

                            if ctx.input(|i| i.pointer.any_pressed()) {
                                if let Some(pt) = ctx.input(|i| i.pointer.interact_pos()) {
                                    if !anchor.contains(pt) && !area_resp.response.rect.contains(pt) {
                                        *v.playlist_menu_open = false;
                                    }
                                }
                            }
                        }
                    }
                }

                // Exact desktop `music.youtube.com` Edit Playlist Modal (GENERAL / COLLABORATE tabs,
                // blue-underlined Title, Description, Privacy dropdown, Voting dropdown, Cancel / Save!)
                if *v.playlist_edit_open {
                    let ctx = ui.ctx().clone();
                    let screen = ctx.screen_rect();
                    let scrim = ctx.layer_painter(egui::LayerId::new(
                        egui::Order::Foreground,
                        egui::Id::new("ytm_modal_scrim"),
                    ));
                    scrim.rect_filled(screen, CornerRadius::ZERO, Color32::from_rgba_premultiplied(0, 0, 0, 155));

                    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                        if *v.playlist_privacy_menu_open || *v.playlist_voting_menu_open {
                            *v.playlist_privacy_menu_open = false;
                            *v.playlist_voting_menu_open = false;
                        } else {
                            *v.playlist_edit_open = false;
                        }
                    }

                    let modal_w = 540.0_f32.min(screen.width() - 40.0);
                    let mut priv_anchor: Option<egui::Rect> = None;
                    let mut vote_anchor: Option<egui::Rect> = None;
                    let area_resp = egui::Area::new(egui::Id::new("ytm_edit_playlist_modal"))
                        .order(egui::Order::Tooltip)
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .show(&ctx, |ui| {
                            Frame::new()
                                .fill(Color32::from_rgb(33, 33, 33))
                                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(56, 56, 56)))
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(Margin::symmetric(24, 22))
                                .show(ui, |ui| {
                                    ui.set_width(modal_w - 48.0);

                                    // Playlist title header (matches real YTM showing "Cool" at top-left!)
                                    ui.label(
                                        RichText::new(&detail.title)
                                            .size(22.0)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                    ui.add_space(18.0);

                                    // Tabs: GENERAL | COLLABORATE with crisp 2px white active underline
                                    ui.horizontal(|ui| {
                                        for (tab_idx, label, tab_w) in [
                                            (0u8, "GENERAL", 76.0_f32),
                                            (1u8, "COLLABORATE", 112.0_f32),
                                        ] {
                                            let active = *v.playlist_edit_tab == tab_idx;
                                            let (rect, r) = ui.allocate_exact_size(
                                                Vec2::new(tab_w, 30.0),
                                                Sense::click(),
                                            );
                                            ui.painter().text(
                                                pos2(rect.center().x, rect.center().y - 2.0),
                                                egui::Align2::CENTER_CENTER,
                                                label,
                                                egui::FontId::proportional(13.0),
                                                if active { Color32::WHITE } else { TEXT_SECONDARY },
                                            );
                                            if active {
                                                ui.painter().line_segment(
                                                    [
                                                        pos2(rect.left(), rect.bottom()),
                                                        pos2(rect.right(), rect.bottom()),
                                                    ],
                                                    Stroke::new(2.0_f32, Color32::WHITE),
                                                );
                                            }
                                            if r.clicked() {
                                                *v.playlist_edit_tab = tab_idx;
                                                *v.playlist_privacy_menu_open = false;
                                                *v.playlist_voting_menu_open = false;
                                            }
                                            ui.add_space(10.0);
                                        }
                                    });
                                    ui.painter().line_segment(
                                        [
                                            pos2(ui.min_rect().left(), ui.cursor().top()),
                                            pos2(ui.min_rect().left() + modal_w - 48.0, ui.cursor().top()),
                                        ],
                                        Stroke::new(1.0_f32, Color32::from_rgb(54, 54, 54)),
                                    );
                                    ui.add_space(20.0);

                                    let field_w = modal_w - 48.0;
                                    if *v.playlist_edit_tab == 0 {
                                        // Title (Material underline input — #3EA6FF blue when focused!)
                                        ui.label(RichText::new("Title").size(12.0).color(TEXT_SECONDARY));
                                        ui.add_space(2.0);
                                        let t_resp = ui.add_sized(
                                            [field_w, 26.0],
                                            egui::TextEdit::singleline(v.playlist_edit_title)
                                                .frame(false)
                                                .text_color(TEXT_PRIMARY),
                                        );
                                        let t_line_col = if t_resp.has_focus() {
                                            Color32::from_rgb(62, 166, 255)
                                        } else {
                                            Color32::from_rgb(90, 90, 90)
                                        };
                                        ui.painter().line_segment(
                                            [
                                                pos2(t_resp.rect.left(), t_resp.rect.bottom() + 2.0),
                                                pos2(t_resp.rect.right(), t_resp.rect.bottom() + 2.0),
                                            ],
                                            Stroke::new(if t_resp.has_focus() { 1.8_f32 } else { 1.0_f32 }, t_line_col),
                                        );
                                        ui.add_space(22.0);

                                        // Description (Material underline input)
                                        ui.label(RichText::new("Description").size(12.0).color(TEXT_SECONDARY));
                                        ui.add_space(2.0);
                                        let d_resp = ui.add_sized(
                                            [field_w, 26.0],
                                            egui::TextEdit::singleline(v.playlist_edit_desc)
                                                .frame(false)
                                                .text_color(TEXT_PRIMARY),
                                        );
                                        let d_line_col = if d_resp.has_focus() {
                                            Color32::from_rgb(62, 166, 255)
                                        } else {
                                            Color32::from_rgb(90, 90, 90)
                                        };
                                        ui.painter().line_segment(
                                            [
                                                pos2(d_resp.rect.left(), d_resp.rect.bottom() + 2.0),
                                                pos2(d_resp.rect.right(), d_resp.rect.bottom() + 2.0),
                                            ],
                                            Stroke::new(if d_resp.has_focus() { 1.8_f32 } else { 1.0_f32 }, d_line_col),
                                        );
                                        ui.add_space(22.0);

                                        // Privacy dropdown trigger (Globe / Link / Lock icon + label + ⌄)
                                        ui.label(RichText::new("Privacy").size(12.0).color(TEXT_SECONDARY));
                                        ui.add_space(4.0);
                                        let drop_w = 190.0_f32;
                                        let (prect, presp) = ui.allocate_exact_size(
                                            Vec2::new(drop_w, 34.0),
                                            Sense::click(),
                                        );
                                        priv_anchor = Some(prect);
                                        let priv_icon = match v.playlist_edit_privacy.as_str() {
                                            "Public" => Icon::Globe,
                                            "Private" => Icon::Lock,
                                            _ => Icon::Link,
                                        };
                                        paint_icon(
                                            ui.painter(),
                                            pos2(prect.left() + 10.0, prect.center().y),
                                            16.0,
                                            priv_icon,
                                            TEXT_PRIMARY,
                                        );
                                        ui.painter().text(
                                            pos2(prect.left() + 32.0, prect.center().y),
                                            egui::Align2::LEFT_CENTER,
                                            v.playlist_edit_privacy.as_str(),
                                            egui::FontId::proportional(14.0),
                                            TEXT_PRIMARY,
                                        );
                                        paint_icon(
                                            ui.painter(),
                                            pos2(prect.right() - 10.0, prect.center().y),
                                            13.0,
                                            Icon::ChevronDown,
                                            TEXT_SECONDARY,
                                        );
                                        ui.painter().line_segment(
                                            [
                                                pos2(prect.left(), prect.bottom()),
                                                pos2(prect.right(), prect.bottom()),
                                            ],
                                            Stroke::new(1.0_f32, Color32::from_rgb(90, 90, 90)),
                                        );
                                        if presp.clicked() {
                                            *v.playlist_privacy_menu_open = !*v.playlist_privacy_menu_open;
                                            *v.playlist_voting_menu_open = false;
                                        }
                                        ui.add_space(18.0);

                                        // Voting dropdown trigger (Vote icon + Everyone / Collaborators only / Voting off + ⌄)
                                        ui.label(RichText::new("Voting").size(12.0).color(TEXT_SECONDARY));
                                        ui.add_space(4.0);
                                        let (vrect, vresp) = ui.allocate_exact_size(
                                            Vec2::new(drop_w, 34.0),
                                            Sense::click(),
                                        );
                                        vote_anchor = Some(vrect);
                                        paint_icon(
                                            ui.painter(),
                                            pos2(vrect.left() + 10.0, vrect.center().y),
                                            16.0,
                                            Icon::Vote,
                                            TEXT_PRIMARY,
                                        );
                                        ui.painter().text(
                                            pos2(vrect.left() + 32.0, vrect.center().y),
                                            egui::Align2::LEFT_CENTER,
                                            v.playlist_edit_voting.as_str(),
                                            egui::FontId::proportional(14.0),
                                            TEXT_PRIMARY,
                                        );
                                        paint_icon(
                                            ui.painter(),
                                            pos2(vrect.right() - 10.0, vrect.center().y),
                                            13.0,
                                            Icon::ChevronDown,
                                            TEXT_SECONDARY,
                                        );
                                        ui.painter().line_segment(
                                            [
                                                pos2(vrect.left(), vrect.bottom()),
                                                pos2(vrect.right(), vrect.bottom()),
                                            ],
                                            Stroke::new(1.0_f32, Color32::from_rgb(90, 90, 90)),
                                        );
                                        if vresp.clicked() {
                                            *v.playlist_voting_menu_open = !*v.playlist_voting_menu_open;
                                            *v.playlist_privacy_menu_open = false;
                                        }

                                        ui.add_space(26.0);
                                        // Bottom-right Cancel + Save pill (GENERAL tab)
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if ytm_white_pill_btn(ui, "Save").clicked() {
                                                let t = v.playlist_edit_title.trim().to_string();
                                                let d = v.playlist_edit_desc.trim().to_string();
                                                let p = v.playlist_edit_privacy.clone();
                                                if !t.is_empty() {
                                                    intents.push(UiIntent::EditPlaylist {
                                                        browse_id: detail.browse_id.clone(),
                                                        title: t,
                                                        description: d,
                                                        privacy: p,
                                                    });
                                                    *v.playlist_privacy_menu_open = false;
                                                    *v.playlist_voting_menu_open = false;
                                                    *v.playlist_edit_open = false;
                                                }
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
                                                *v.playlist_privacy_menu_open = false;
                                                *v.playlist_voting_menu_open = false;
                                                *v.playlist_edit_open = false;
                                            }
                                        });
                                    } else {
                                        // Exact desktop `music.youtube.com` COLLABORATE tab!
                                        // Row 1: Collaborate toggle
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                ui.label(
                                                    RichText::new("Collaborate")
                                                        .size(15.0)
                                                        .color(TEXT_PRIMARY),
                                                );
                                                ui.add_space(2.0);
                                                ui.label(
                                                    RichText::new("Collaborators can add videos")
                                                        .size(12.5)
                                                        .color(TEXT_SECONDARY),
                                                );
                                            });
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ytm_toggle_switch(ui, v.playlist_collab_enabled, true)
                                                        .clicked()
                                                    {
                                                        if !*v.playlist_collab_enabled
                                                            && v.playlist_edit_voting.as_str()
                                                                == "Collaborators only"
                                                        {
                                                            *v.playlist_edit_voting =
                                                                "Voting off".to_string();
                                                        }
                                                    }
                                                },
                                            );
                                        });

                                        ui.add_space(18.0);

                                        // Row 2: Allow new collaborators toggle (dimmed when Collaborate is off)
                                        let collab_on = *v.playlist_collab_enabled;
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                ui.label(
                                                    RichText::new("Allow new collaborators")
                                                        .size(15.0)
                                                        .color(if collab_on { TEXT_PRIMARY } else { TEXT_MUTED }),
                                                );
                                                ui.add_space(2.0);
                                                ui.label(
                                                    RichText::new(
                                                        "Turn off to prevent new people from adding videos",
                                                    )
                                                    .size(12.5)
                                                    .color(if collab_on { TEXT_SECONDARY } else { Color32::from_rgb(95, 95, 95) }),
                                                );
                                            });
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let _ = ytm_toggle_switch(
                                                        ui,
                                                        v.playlist_collab_allow_new,
                                                        collab_on,
                                                    );
                                                },
                                            );
                                        });

                                        ui.add_space(18.0);

                                        // Row 3: Rounded dark pill `[Copy icon] Copy invite link`
                                        let (crect, cresp) = ui.allocate_exact_size(
                                            Vec2::new(158.0, 36.0),
                                            Sense::click(),
                                        );
                                        let pill_bg = if cresp.hovered() {
                                            Color32::from_rgb(62, 62, 62)
                                        } else {
                                            Color32::from_rgb(48, 48, 48)
                                        };
                                        ui.painter().rect_filled(crect, CornerRadius::same(18), pill_bg);
                                        paint_icon(
                                            ui.painter(),
                                            pos2(crect.left() + 22.0, crect.center().y),
                                            15.0,
                                            Icon::Copy,
                                            TEXT_PRIMARY,
                                        );
                                        ui.painter().text(
                                            pos2(crect.left() + 40.0, crect.center().y),
                                            egui::Align2::LEFT_CENTER,
                                            "Copy invite link",
                                            egui::FontId::proportional(13.5),
                                            TEXT_PRIMARY,
                                        );
                                        if cresp.clicked() {
                                            intents.push(UiIntent::CopyText {
                                                text: playlist_share_url.clone(),
                                                toast: "Invite link copied".into(),
                                            });
                                        }

                                        ui.add_space(28.0);
                                        ui.painter().line_segment(
                                            [
                                                pos2(ui.min_rect().left(), ui.cursor().top()),
                                                pos2(ui.min_rect().left() + field_w, ui.cursor().top()),
                                            ],
                                            Stroke::new(1.0_f32, Color32::from_rgb(54, 54, 54)),
                                        );
                                        ui.add_space(14.0);

                                        // Bottom-right solid white `Done` pill (exact YTM Collaborate footer!)
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if ytm_white_pill_btn(ui, "Done").clicked() {
                                                *v.playlist_edit_open = false;
                                            }
                                        });
                                    }
                                });
                        });

                    // Real floating Privacy dropdown menu (Public / Unlisted / Private with icons & descriptions!)
                    let mut sub_menu_rect: Option<egui::Rect> = None;
                    if *v.playlist_privacy_menu_open {
                        if let Some(pa) = priv_anchor {
                            let resp = egui::Area::new(egui::Id::new("ytm_privacy_dropdown"))
                                .order(egui::Order::Debug)
                                .fixed_pos(pos2(pa.left(), pa.top()))
                                .show(&ctx, |ui| {
                                    Frame::new()
                                        .fill(Color32::from_rgb(40, 40, 40))
                                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(64, 64, 64)))
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::symmetric(0, 6))
                                        .show(ui, |ui| {
                                            ui.set_width(276.0);
                                            for (icon, name, desc) in [
                                                (Icon::Globe, "Public", "Anyone can search for and view"),
                                                (Icon::Link, "Unlisted", "Anyone with the link can view"),
                                                (Icon::Lock, "Private", "Only you can view"),
                                            ] {
                                                let sel = v.playlist_edit_privacy.as_str() == name;
                                                if ytm_rich_dropdown_row(ui, Some(icon), name, desc, sel, true)
                                                    .clicked()
                                                {
                                                    *v.playlist_edit_privacy = name.to_string();
                                                    *v.playlist_privacy_menu_open = false;
                                                }
                                            }
                                        });
                                });
                            sub_menu_rect = Some(resp.response.rect);
                        }
                    }

                    // Real floating Voting dropdown menu (Everyone / Collaborators only / Voting off!)
                    if *v.playlist_voting_menu_open {
                        if let Some(va) = vote_anchor {
                            let collab_on = *v.playlist_collab_enabled;
                            let resp = egui::Area::new(egui::Id::new("ytm_voting_dropdown"))
                                .order(egui::Order::Debug)
                                .fixed_pos(pos2(va.left(), va.top()))
                                .show(&ctx, |ui| {
                                    Frame::new()
                                        .fill(Color32::from_rgb(40, 40, 40))
                                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(64, 64, 64)))
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::symmetric(0, 6))
                                        .show(ui, |ui| {
                                            ui.set_width(250.0);
                                            for (name, desc, enabled) in [
                                                ("Everyone", "Anyone can vote", true),
                                                ("Collaborators only", "Only collaborators can vote", collab_on),
                                                ("Voting off", "No one can vote", true),
                                            ] {
                                                let sel = v.playlist_edit_voting.as_str() == name;
                                                if ytm_rich_dropdown_row(ui, None, name, desc, sel, enabled)
                                                    .clicked()
                                                    && enabled
                                                {
                                                    *v.playlist_edit_voting = name.to_string();
                                                    *v.playlist_voting_menu_open = false;
                                                }
                                            }
                                        });
                                });
                            sub_menu_rect = Some(resp.response.rect);
                        }
                    }

                    if ctx.input(|i| i.pointer.any_pressed()) {
                        if let Some(pt) = ctx.input(|i| i.pointer.interact_pos()) {
                            let in_sub = sub_menu_rect.map(|r| r.contains(pt)).unwrap_or(false);
                            let in_priv = priv_anchor.map(|r| r.contains(pt)).unwrap_or(false);
                            let in_vote = vote_anchor.map(|r| r.contains(pt)).unwrap_or(false);
                            if *v.playlist_privacy_menu_open && !in_sub && !in_priv {
                                *v.playlist_privacy_menu_open = false;
                            } else if *v.playlist_voting_menu_open && !in_sub && !in_vote {
                                *v.playlist_voting_menu_open = false;
                            } else if !area_resp.response.rect.contains(pt) && !in_sub {
                                *v.playlist_privacy_menu_open = false;
                                *v.playlist_voting_menu_open = false;
                                *v.playlist_edit_open = false;
                            }
                        }
                    }
                }

                // Exact desktop `music.youtube.com` Share Dialog (WhatsApp, X, Facebook, Messages,
                // Email, Reddit circular buttons + URL box with Copy pill + Invite collaborators!)
                if *v.playlist_share_open {
                    let ctx = ui.ctx().clone();
                    let screen = ctx.screen_rect();
                    let scrim = ctx.layer_painter(egui::LayerId::new(
                        egui::Order::Foreground,
                        egui::Id::new("ytm_share_scrim"),
                    ));
                    scrim.rect_filled(screen, CornerRadius::ZERO, Color32::from_rgba_premultiplied(0, 0, 0, 155));

                    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                        *v.playlist_share_open = false;
                    }

                    let modal_w = 500.0_f32.min(screen.width() - 40.0);
                    let enc_url = url::form_urlencoded::byte_serialize(playlist_share_url.as_bytes())
                        .collect::<String>();
                    let enc_title = url::form_urlencoded::byte_serialize(detail.title.as_bytes())
                        .collect::<String>();

                    let area_resp = egui::Area::new(egui::Id::new("ytm_share_playlist_modal"))
                        .order(egui::Order::Tooltip)
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .show(&ctx, |ui| {
                            Frame::new()
                                .fill(Color32::from_rgb(33, 33, 33))
                                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(56, 56, 56)))
                                .corner_radius(CornerRadius::same(14))
                                .inner_margin(Margin::symmetric(24, 20))
                                .show(ui, |ui| {
                                    ui.set_width(modal_w - 48.0);

                                    // Header: "Share" + X close button
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("Share").size(18.0).color(TEXT_PRIMARY));
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if icon_button(
                                                ui,
                                                Icon::Close,
                                                15.0,
                                                30.0,
                                                TEXT_SECONDARY,
                                                Color32::WHITE,
                                                "Close",
                                            )
                                            .clicked()
                                            {
                                                *v.playlist_share_open = false;
                                            }
                                        });
                                    });
                                    ui.add_space(18.0);

                                    // 6 Share target circular icons matching desktop YTM!
                                    let targets: [(&str, Color32, String); 6] = [
                                        (
                                            "WhatsApp",
                                            Color32::from_rgb(37, 211, 102),
                                            format!("https://api.whatsapp.com/send?text={enc_url}"),
                                        ),
                                        (
                                            "X",
                                            Color32::from_rgb(10, 10, 10),
                                            format!("https://twitter.com/intent/tweet?text={enc_title}&url={enc_url}"),
                                        ),
                                        (
                                            "Facebook",
                                            Color32::from_rgb(24, 119, 242),
                                            format!("https://www.facebook.com/sharer/sharer.php?u={enc_url}"),
                                        ),
                                        (
                                            "Messages",
                                            Color32::WHITE,
                                            format!("sms:?body={enc_url}"),
                                        ),
                                        (
                                            "Email",
                                            Color32::from_rgb(136, 136, 136),
                                            format!("mailto:?subject={enc_title}&body={enc_url}"),
                                        ),
                                        (
                                            "Reddit",
                                            Color32::from_rgb(255, 69, 0),
                                            format!("https://www.reddit.com/submit?url={enc_url}&title={enc_title}"),
                                        ),
                                    ];

                                    ui.horizontal(|ui| {
                                        let slot_w = (modal_w - 48.0) / 6.0;
                                        ui.spacing_mut().item_spacing.x = 0.0;
                                        for (idx, (label, bg, href)) in targets.into_iter().enumerate() {
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(slot_w, 78.0),
                                                egui::Layout::top_down(egui::Align::Center),
                                                |ui| {
                                                    let (crect, cresp) = ui.allocate_exact_size(
                                                        Vec2::splat(52.0),
                                                        Sense::click(),
                                                    );
                                                    ui.painter().circle_filled(crect.center(), 25.0, bg);
                                                    paint_share_brand_icon(
                                                        ui.painter(),
                                                        crect.center(),
                                                        25.0,
                                                        idx,
                                                    );
                                                    ui.add_space(6.0);
                                                    ui.label(
                                                        RichText::new(label)
                                                            .size(11.5)
                                                            .color(TEXT_PRIMARY),
                                                    );
                                                    if cresp.clicked() {
                                                        open_in_shell(&href);
                                                        *v.playlist_share_open = false;
                                                    }
                                                },
                                            );
                                        }
                                    });

                                    ui.add_space(18.0);

                                    // Rounded URL box with Copy pill button (exact desktop YTM!)
                                    Frame::new()
                                        .fill(Color32::from_rgb(18, 18, 18))
                                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(60, 60, 60)))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(14, 10))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                let url_w = (modal_w - 48.0 - 28.0 - 82.0).max(120.0);
                                                ui.allocate_ui_with_layout(
                                                    Vec2::new(url_w, 28.0),
                                                    egui::Layout::left_to_right(egui::Align::Center),
                                                    |ui| {
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(&playlist_share_url)
                                                                    .size(13.5)
                                                                    .color(TEXT_PRIMARY),
                                                            )
                                                            .truncate(),
                                                        );
                                                    },
                                                );
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        let copy_btn = egui::Button::new(
                                                            RichText::new("Copy")
                                                                .size(13.0)
                                                                .strong()
                                                                .color(TEXT_PRIMARY),
                                                        )
                                                        .fill(Color32::from_rgb(33, 33, 33))
                                                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(76, 76, 76)))
                                                        .corner_radius(CornerRadius::same(16))
                                                        .min_size(Vec2::new(66.0, 30.0));
                                                        if ui.add(copy_btn).clicked() {
                                                            intents.push(UiIntent::CopyText {
                                                                text: playlist_share_url.clone(),
                                                                toast: "Link copied to clipboard".into(),
                                                            });
                                                            *v.playlist_share_open = false;
                                                        }
                                                    },
                                                );
                                            });
                                        });

                                    ui.add_space(16.0);

                                    // Bottom row: "Invite collaborators" -> opens Collaborate tab cleanly!
                                    if ytm_menu_row(ui, Icon::PersonAdd, "Invite collaborators").clicked() {
                                        *v.playlist_share_open = false;
                                        *v.playlist_edit_tab = 1;
                                        *v.playlist_edit_title = detail.title.clone();
                                        *v.playlist_edit_desc =
                                            detail.description.clone().unwrap_or_default();
                                        *v.playlist_edit_open = true;
                                    }
                                });
                        });

                    if ctx.input(|i| i.pointer.any_pressed()) {
                        if let Some(pt) = ctx.input(|i| i.pointer.interact_pos()) {
                            if !area_resp.response.rect.contains(pt) {
                                *v.playlist_share_open = false;
                            }
                        }
                    }
                }

                // Inline Delete Playlist confirmation dialog
                if *v.playlist_confirm_delete {
                    let ctx = ui.ctx().clone();
                    egui::Window::new("Delete playlist")
                        .collapsible(false)
                        .resizable(false)
                        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                        .frame(
                            Frame::new()
                                .fill(Color32::from_rgb(33, 33, 33))
                                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(60, 60, 60)))
                                .corner_radius(CornerRadius::same(14))
                                .inner_margin(Margin::same(20)),
                        )
                        .show(&ctx, |ui| {
                            ui.set_min_width(340.0);
                            ui.label(
                                RichText::new(format!(
                                    "Are you sure you want to delete \"{}\"?",
                                    detail.title
                                ))
                                .size(14.0)
                                .color(TEXT_PRIMARY),
                            );
                            ui.add_space(16.0);
                            ui.horizontal(|ui| {
                                let del_btn = egui::Button::new(
                                    RichText::new("Delete")
                                        .size(13.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(Color32::from_rgb(220, 38, 38))
                                .corner_radius(CornerRadius::same(18))
                                .min_size(Vec2::new(88.0, 34.0));
                                if ui.add(del_btn).clicked() {
                                    *v.playlist_confirm_delete = false;
                                    intents.push(UiIntent::DeletePlaylist {
                                        browse_id: detail.browse_id.clone(),
                                        title: detail.title.clone(),
                                    });
                                }
                                if ytm_outline_pill_btn(ui, "Cancel").clicked() {
                                    *v.playlist_confirm_delete = false;
                                }
                            });
                        });
                }
            },
        );

        ui.add_space(24.0);

        // Right column: desktop YTM `Sort` bar + optional "Find in playlist" input + virtualized tracklist!
        ui.vertical(|ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let sort_btn = egui::Button::new(
                    RichText::new(format!("≡  {}", v.playlist_sort.label()))
                        .size(13.0)
                        .color(TEXT_SECONDARY),
                )
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE)
                .corner_radius(CornerRadius::same(8));
                if ui.add(sort_btn).on_hover_text("Change sort order").clicked() {
                    *v.playlist_sort = v.playlist_sort.cycle();
                }

                if *v.playlist_find_open {
                    ui.add_space(12.0);
                    Frame::new()
                        .fill(Color32::from_rgba_premultiplied(24, 24, 24, 24))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgba_premultiplied(46, 46, 46, 46)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(10, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (sr, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                                paint_icon(ui.painter(), sr.center(), 13.0, Icon::Search, TEXT_SECONDARY);
                                ui.add_sized(
                                    [200.0, 20.0],
                                    egui::TextEdit::singleline(v.playlist_find_query)
                                        .frame(false)
                                        .hint_text("Find in playlist..."),
                                );
                                if icon_button(
                                    ui,
                                    Icon::Close,
                                    11.0,
                                    20.0,
                                    TEXT_SECONDARY,
                                    Color32::WHITE,
                                    "Close filter",
                                )
                                .clicked()
                                {
                                    v.playlist_find_query.clear();
                                    *v.playlist_find_open = false;
                                }
                            });
                        });
                }
            });
            ui.add_space(4.0);

            // Compute filtered & sorted index mapping without cloning all tracks unnecessarily
            let filter_q = v.playlist_find_query.trim().to_ascii_lowercase();
            let mut order: Vec<usize> = (0..detail.tracks.len())
                .filter(|&idx| {
                    if filter_q.is_empty() {
                        return true;
                    }
                    let t = &detail.tracks[idx];
                    t.title.to_ascii_lowercase().contains(&filter_q)
                        || t.artist_display().to_ascii_lowercase().contains(&filter_q)
                        || t.album
                            .as_deref()
                            .map(|a| a.to_ascii_lowercase().contains(&filter_q))
                            .unwrap_or(false)
                })
                .collect();
            match *v.playlist_sort {
                PlaylistSort::Default => {}
                PlaylistSort::Title => order.sort_by(|&a, &b| {
                    detail.tracks[a]
                        .title
                        .to_ascii_lowercase()
                        .cmp(&detail.tracks[b].title.to_ascii_lowercase())
                }),
                PlaylistSort::Artist => order.sort_by(|&a, &b| {
                    detail.tracks[a]
                        .artist_display()
                        .to_ascii_lowercase()
                        .cmp(&detail.tracks[b].artist_display().to_ascii_lowercase())
                }),
                PlaylistSort::Duration => order.sort_by(|&a, &b| {
                    detail.tracks[a]
                        .duration_secs
                        .unwrap_or(0)
                        .cmp(&detail.tracks[b].duration_secs.unwrap_or(0))
                }),
            }

            let row_h = if v.settings.compact_mode { 46.0 } else { 58.0 };
            ScrollArea::vertical().drag_to_scroll(false)
                .id_salt(("playlist_rows", &detail.browse_id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for row_i in 0..order.len() {
                        let track = &detail.tracks[order[row_i]];
                        let is_cur = v.current_track.map(|c| c.video_id == track.video_id).unwrap_or(false);
                        let is_dl = v.offline.is_downloaded(&track.video_id);
                        let dl_st = v.offline.download_status(&track.video_id);
                        if let Some(act) = render_track_row(
                            ui,
                            if detail.is_album { Some(row_i) } else { None },
                            track,
                            is_cur,
                            is_dl,
                            dl_st.as_ref(),
                            v.settings.compact_mode,
                            v.settings.offline_mode,
                            false,
                            accent,
                            v.images,
                        ) {
                            match act {
                                TrackRowAction::Play => {
                                    let ordered_tracks: Vec<Track> =
                                        order.iter().map(|&idx| detail.tracks[idx].clone()).collect();
                                    intents.push(UiIntent::PlayList {
                                        tracks: ordered_tracks,
                                        start_index: row_i,
                                        shuffle: false,
                                    });
                                }
                                TrackRowAction::AddToQueue => intents.push(UiIntent::AddToQueue(track.clone())),
                                TrackRowAction::Download => intents.push(UiIntent::DownloadTrack(track.clone())),
                                TrackRowAction::Like => intents.push(UiIntent::ToggleLikeTrack(track.clone())),
                                TrackRowAction::Dislike => intents.push(UiIntent::ToggleDislikeTrack(track.clone())),
                                TrackRowAction::OpenMenu(anchor) => intents.push(UiIntent::OpenTrackMenu {
                                    track: track.clone(),
                                    anchor,
                                }),
                                TrackRowAction::DeleteOffline => {}
                            }
                        }
                    }
                    if !detail.related_shelves.is_empty() {
                        ui.add_space(28.0);
                        render_shelves_list(
                            ui,
                            &detail.related_shelves,
                            "album_related_shelf",
                            accent,
                            v.images,
                            intents,
                        );
                    }
                    let _ = row_h;
                });
        });
    });
}

/// Full desktop `music.youtube.com` Artist / Channel page (`UC...` / `MPLA...`):
/// Hero banner fading into `#030303`, Artist Name, monthly audience, expandable bio,
/// `Shuffle` + `Mix` + `Subscribe` + `⋮` Share, `Top songs` + `Show all`, and all Artist shelves!
pub fn render_artist(ui: &mut Ui, v: &mut ViewCtx<'_>, intents: &mut Vec<UiIntent>) {
    let accent = accent_color(v.settings.accent);

    if v.artist_loading {
        ScrollArea::vertical().drag_to_scroll(false)
            .id_salt("artist_skel_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                skeleton_rect(ui, Vec2::new(ui.available_width(), 220.0), 14, 0.0);
                ui.add_space(24.0);
                render_skeleton_track_rows(ui, 5, v.settings.compact_mode);
                ui.add_space(20.0);
                render_skeleton_shelves(ui, 2);
            });
        return;
    }

    let Some(artist) = v.artist_detail else {
        ui.label(RichText::new("Artist page unavailable").color(TEXT_SECONDARY));
        return;
    };

    // Ambient hero backdrop from artist banner/avatar
    let bd_url = artist.banner_url.as_deref().or(artist.avatar_url.as_deref());
    if let Some(bd) = v.images.get_blurred_backdrop(None, bd_url) {
        let full_rect = ui.max_rect();
        let total_h = v.backdrop_total_h;
        let bd_rect = egui::Rect::from_min_size(
            pos2(full_rect.left() - 32.0, full_rect.top() - 20.0),
            Vec2::new(full_rect.width() + 64.0, (total_h - 64.0).max(240.0)),
        );
        paint_blurred_cover_backdrop(ui.painter(), bd_rect, &bd, 64.0 / total_h, 1.0);
    }

    ScrollArea::vertical().drag_to_scroll(false)
        .id_salt(("artist_page_scroll", &artist.browse_id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // 1. Artist Hero Header
            ui.add_space(20.0);
            ui.horizontal(|ui| {
                if let Some(ref av_url) = artist.avatar_url {
                    let av = v.images.get_or_load(None, Some(av_url.as_str()));
                    draw_thumb(ui, av.as_ref(), Vec2::splat(112.0), 56, accent, false);
                    ui.add_space(20.0);
                }
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(&artist.name)
                            .size(40.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    if !artist.subtitle.is_empty() {
                        ui.add_space(2.0);
                        ui.label(RichText::new(&artist.subtitle).size(14.0).color(TEXT_SECONDARY));
                    }
                    if let Some(ref desc) = artist.description {
                        ui.add_space(8.0);
                        let shown = if *v.artist_bio_expanded {
                            desc.clone()
                        } else {
                            truncate_str(desc, 190)
                        };
                        ui.allocate_ui_with_layout(
                            Vec2::new((ui.available_width()).min(720.0), 0.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                ui.add(
                                    egui::Label::new(RichText::new(shown).size(13.5).color(TEXT_PRIMARY))
                                        .wrap(),
                                );
                            },
                        );
                        if desc.chars().count() > 190 {
                            let toggle_lbl = if *v.artist_bio_expanded { "LESS" } else { "MORE" };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(toggle_lbl)
                                            .size(12.0)
                                            .strong()
                                            .color(TEXT_SECONDARY),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE),
                                )
                                .clicked()
                            {
                                *v.artist_bio_expanded = !*v.artist_bio_expanded;
                            }
                        }
                    }

                    ui.add_space(14.0);
                    // Action pills: Shuffle (white), Mix (white), Subscribe (outlined), Share
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        if ytm_white_pill_btn(ui, "Shuffle").clicked() {
                            if !artist.top_songs.is_empty() {
                                intents.push(UiIntent::PlayList {
                                    tracks: artist.top_songs.clone(),
                                    start_index: 0,
                                    shuffle: true,
                                });
                            } else if let Some(ref pid) = artist.shuffle_playlist_id {
                                intents.push(UiIntent::PlayBrowse {
                                    browse_id: format!("VL{pid}"),
                                    shuffle: true,
                                });
                            }
                        }

                        if ytm_white_pill_btn(ui, "Mix").clicked() {
                            if let Some(ref rid) = artist.radio_playlist_id {
                                intents.push(UiIntent::StartPlaylistMix {
                                    browse_id: rid.clone(),
                                    fallback_seed: artist.top_songs.first().map(|t| t.video_id.clone()),
                                });
                            } else if let Some(first) = artist.top_songs.first() {
                                intents.push(UiIntent::StartTrackMix(first.clone()));
                            }
                        }

                        if let Some(ref cid) = artist.channel_id {
                            let sub_lbl = match (&artist.subscriber_count, artist.subscribed) {
                                (Some(cnt), true) => format!("Subscribed  {cnt}"),
                                (Some(cnt), false) => format!("Subscribe  {cnt}"),
                                (None, true) => "Subscribed".to_string(),
                                (None, false) => "Subscribe".to_string(),
                            };
                            let sub_btn = egui::Button::new(
                                RichText::new(sub_lbl)
                                    .size(13.5)
                                    .strong()
                                    .color(if artist.subscribed { Color32::WHITE } else { Color32::WHITE }),
                            )
                            .fill(if artist.subscribed {
                                Color32::from_rgb(42, 42, 42)
                            } else {
                                Color32::TRANSPARENT
                            })
                            .stroke(Stroke::new(
                                1.2_f32,
                                if artist.subscribed {
                                    Color32::from_rgb(90, 90, 90)
                                } else {
                                    accent
                                },
                            ))
                            .corner_radius(CornerRadius::same(18))
                            .min_size(Vec2::new(112.0, 34.0));
                            if ui.add(sub_btn).clicked() {
                                intents.push(UiIntent::ToggleSubscribeArtist {
                                    channel_id: cid.clone(),
                                    subscribe: !artist.subscribed,
                                });
                            }
                        }

                        if ytm_circle_action_btn(ui, Icon::Share, 15.0, 36.0, false, "Copy artist link").clicked() {
                            intents.push(UiIntent::CopyText {
                                text: format!("https://music.youtube.com/channel/{}", artist.browse_id),
                                toast: "Artist link copied to clipboard".into(),
                            });
                        }
                    });
                });
            });

            ui.add_space(30.0);

            // 2. Top Songs section
            if !artist.top_songs.is_empty() {
                ui.label(RichText::new("Top songs").size(24.0).strong().color(TEXT_PRIMARY));
                ui.add_space(10.0);
                for (i, track) in artist.top_songs.iter().enumerate() {
                    let is_cur = v
                        .current_track
                        .map(|c| c.video_id == track.video_id)
                        .unwrap_or(false);
                    let is_dl = v.offline.is_downloaded(&track.video_id);
                    let dl_st = v.offline.download_status(&track.video_id);
                    if let Some(act) = render_track_row(
                        ui,
                        None,
                        track,
                        is_cur,
                        is_dl,
                        dl_st.as_ref(),
                        v.settings.compact_mode,
                        v.settings.offline_mode,
                        false,
                        accent,
                        v.images,
                    ) {
                        match act {
                            TrackRowAction::Play => intents.push(UiIntent::PlayList {
                                tracks: artist.top_songs.clone(),
                                start_index: i,
                                shuffle: false,
                            }),
                            TrackRowAction::AddToQueue => {
                                intents.push(UiIntent::AddToQueue(track.clone()))
                            }
                            TrackRowAction::Download => {
                                intents.push(UiIntent::DownloadTrack(track.clone()))
                            }
                            TrackRowAction::Like => {
                                intents.push(UiIntent::ToggleLikeTrack(track.clone()))
                            }
                            TrackRowAction::Dislike => {
                                intents.push(UiIntent::ToggleDislikeTrack(track.clone()))
                            }
                            TrackRowAction::OpenMenu(anchor) => {
                                intents.push(UiIntent::OpenTrackMenu {
                                    track: track.clone(),
                                    anchor,
                                })
                            }
                            TrackRowAction::DeleteOffline => {}
                        }
                    }
                }
                if let Some(ref songs_bid) = artist.top_songs_browse_id {
                    ui.add_space(10.0);
                    if ytm_outline_pill_btn(ui, "Show all").clicked() {
                        intents.push(UiIntent::OpenBrowse {
                            browse_id: songs_bid.clone(),
                        });
                    }
                }
                ui.add_space(28.0);
            }

            // 3. All Artist Shelves (Albums, Singles & EPs, Videos, Live performances, Featured on, Fans might also like)
            if !artist.shelves.is_empty() {
                render_shelves_list(
                    ui,
                    &artist.shelves,
                    "artist_shelf",
                    accent,
                    v.images,
                    intents,
                );
            }
        });
}

/// Sleek YouTube Music Material pill toggle switch (white track when ON, dark muted when OFF).
fn ytm_toggle_switch(ui: &mut Ui, value: &mut bool, enabled: bool) -> egui::Response {
    let size = Vec2::new(42.0, 22.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if enabled && resp.clicked() {
        *value = !*value;
    }
    let track_col = if !enabled {
        Color32::from_rgb(70, 70, 70)
    } else if *value {
        Color32::WHITE
    } else {
        Color32::from_rgb(100, 100, 100)
    };
    let knob_col = if !enabled {
        Color32::from_rgb(38, 38, 38)
    } else {
        Color32::from_rgb(20, 20, 20)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(11), track_col);
    let knob_x = if *value {
        rect.right() - 11.0
    } else {
        rect.left() + 11.0
    };
    ui.painter()
        .circle_filled(pos2(knob_x, rect.center().y), 8.0, knob_col);
    resp
}

/// Rich two-line dropdown menu row matching desktop `music.youtube.com` Privacy & Voting menus!
fn ytm_rich_dropdown_row(
    ui: &mut Ui,
    icon: Option<Icon>,
    title: &str,
    subtitle: &str,
    selected: bool,
    enabled: bool,
) -> egui::Response {
    let w = ui.available_width();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 56.0), sense);
    let bg = if selected {
        Color32::from_rgb(66, 66, 66)
    } else if enabled && resp.hovered() {
        Color32::from_rgb(54, 54, 54)
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, bg);
    }

    let text_x = if let Some(ic) = icon {
        paint_icon(
            ui.painter(),
            pos2(rect.left() + 26.0, rect.center().y),
            18.0,
            ic,
            if enabled { TEXT_SECONDARY } else { TEXT_MUTED },
        );
        rect.left() + 56.0
    } else {
        rect.left() + 20.0
    };

    let title_col = if enabled { Color32::WHITE } else { Color32::from_rgb(112, 112, 112) };
    let sub_col = if enabled { TEXT_SECONDARY } else { Color32::from_rgb(96, 96, 96) };
    ui.painter().text(
        pos2(text_x, rect.top() + 18.0),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(14.5),
        title_col,
    );
    ui.painter().text(
        pos2(text_x, rect.top() + 38.0),
        egui::Align2::LEFT_CENTER,
        subtitle,
        egui::FontId::proportional(12.5),
        sub_col,
    );
    resp
}

fn playlist_url_for_browse_id(browse_id: &str) -> String {
    if let Some(list_id) = browse_id.strip_prefix("VL") {
        format!("https://music.youtube.com/playlist?list={list_id}")
    } else if browse_id.starts_with("PL") || browse_id.starts_with("OLAK") {
        format!("https://music.youtube.com/playlist?list={browse_id}")
    } else {
        format!("https://music.youtube.com/browse/{browse_id}")
    }
}

/// Single dark context-menu row matching desktop `music.youtube.com` `⋮` playlist menu.
fn ytm_menu_row(ui: &mut Ui, icon: Icon, label: &str) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 40.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(6),
            Color32::from_rgba_premultiplied(24, 24, 24, 24),
        );
    }
    paint_icon(
        ui.painter(),
        pos2(rect.left() + 20.0, rect.center().y),
        16.0,
        icon,
        TEXT_PRIMARY,
    );
    ui.painter().text(
        pos2(rect.left() + 46.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(14.0),
        TEXT_PRIMARY,
    );
    resp
}

/// Circular action button used on YTM Playlist pages (big solid white Play circle or translucent dark secondary circles).
fn ytm_circle_action_btn(
    ui: &mut Ui,
    icon: Icon,
    icon_size: f32,
    diameter: f32,
    primary_white: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::click());
    let bg = if primary_white {
        if resp.hovered() {
            Color32::from_rgb(235, 235, 235)
        } else {
            Color32::WHITE
        }
    } else if resp.hovered() {
        Color32::from_rgba_premultiplied(46, 46, 46, 46)
    } else {
        Color32::from_rgba_premultiplied(26, 26, 26, 26)
    };
    let fg = if primary_white { Color32::BLACK } else { Color32::WHITE };

    ui.painter().circle_filled(rect.center(), diameter * 0.5, bg);
    paint_icon(ui.painter(), rect.center(), icon_size, icon, fg);
    resp.on_hover_text(tooltip)
}

/// Exact YouTube Music desktop "Now Playing + Up Next" split player overlay!
pub fn render_player_overlay(ui: &mut Ui, v: &mut ViewCtx<'_>, intents: &mut Vec<UiIntent>) {
    let accent = accent_color(v.settings.accent);
    if let Some(track) = v.current_track {
        if let Some(bd) = v.images.get_blurred_backdrop(
            track.local_thumb_path.as_deref(),
            track.thumbnail_url.as_deref(),
        ) {
            let full_rect = ui.max_rect();
            let total_h = v.backdrop_total_h;
            let bd_rect = egui::Rect::from_min_size(
                egui::pos2(full_rect.left() - 32.0, full_rect.top() - 20.0),
                Vec2::new(full_rect.width() + 64.0, (total_h - 64.0).max(200.0)),
            );
            paint_blurred_cover_backdrop(ui.painter(), bd_rect, &bd, 64.0 / total_h, 1.0);
        }
    }
    let total_w = ui.available_width();
    let left_w = (total_w * 0.52).clamp(280.0, 560.0);

    ui.horizontal_top(|ui| {
        // Left: Desktop `music.youtube.com` `Song | Video` toggle pill + centered Square Art or Live 16:9 Music Video!
        ui.allocate_ui_with_layout(
            Vec2::new(left_w, ui.available_height()),
            egui::Layout::top_down(egui::Align::Center),
            |ui| {
                ui.add_space(12.0);
                // Exact desktop `music.youtube.com` `Song | Video` segmented toggle pill
                if !v.settings.offline_mode && v.current_track.is_some() {
                    let pill_w = 136.0_f32;
                    let pill_h = 34.0_f32;
                    let (prect, _) = ui.allocate_exact_size(Vec2::new(pill_w, pill_h), Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(prect, CornerRadius::same(17), Color32::from_rgb(33, 33, 33));
                    p.rect_stroke(
                        prect,
                        CornerRadius::same(17),
                        Stroke::new(1.0_f32, Color32::from_rgb(54, 54, 54)),
                        egui::StrokeKind::Inside,
                    );
                    let song_r = egui::Rect::from_min_max(
                        prect.min,
                        pos2(prect.center().x, prect.bottom()),
                    );
                    let vid_r = egui::Rect::from_min_max(
                        pos2(prect.center().x, prect.top()),
                        prect.max,
                    );
                    let song_resp = ui.interact(song_r, ui.id().with("np_mode_song"), Sense::click());
                    let vid_resp = ui.interact(vid_r, ui.id().with("np_mode_video"), Sense::click());
                    if !v.video_mode {
                        p.rect_filled(song_r.shrink(2.0), CornerRadius::same(15), Color32::from_rgb(64, 64, 64));
                    } else {
                        p.rect_filled(vid_r.shrink(2.0), CornerRadius::same(15), Color32::from_rgb(64, 64, 64));
                    }
                    p.text(
                        song_r.center(),
                        egui::Align2::CENTER_CENTER,
                        "Song",
                        egui::FontId::proportional(13.0),
                        if !v.video_mode { Color32::WHITE } else { TEXT_SECONDARY },
                    );
                    p.text(
                        vid_r.center(),
                        egui::Align2::CENTER_CENTER,
                        "Video",
                        egui::FontId::proportional(13.0),
                        if v.video_mode { Color32::WHITE } else { TEXT_SECONDARY },
                    );
                    if song_resp.clicked() && v.video_mode {
                        intents.push(UiIntent::SetVideoMode(false));
                    }
                    if vid_resp.clicked() && !v.video_mode {
                        intents.push(UiIntent::SetVideoMode(true));
                    }
                }

                if v.video_mode && !v.settings.offline_mode {
                    let vid_w = (left_w - 16.0).clamp(320.0, 820.0);
                    let vid_h = (vid_w * 9.0 / 16.0).round();
                    ui.add_space(((ui.available_height() - vid_h - 60.0) * 0.42).max(16.0));
                    let (vrect, vresp) = ui.allocate_exact_size(Vec2::new(vid_w, vid_h), Sense::click());
                    let p = ui.painter();
                    p.rect_filled(vrect, CornerRadius::same(8), Color32::BLACK);

                    if let Some(tex) = v.video_texture {
                        p.image(
                            tex.id(),
                            vrect,
                            egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else if let Some(track) = v.current_track {
                        // Show crisp 16:9 poster frame while pure-Rust H.264 stream buffers
                        if let Some(poster) = v.images.get_or_load_wide(
                            track.local_thumb_path.as_deref(),
                            track.thumbnail_url.as_deref(),
                        ) {
                            p.image(
                                poster.id(),
                                vrect,
                                egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        if v.video_loading {
                            p.rect_filled(
                                vrect,
                                CornerRadius::same(8),
                                Color32::from_rgba_premultiplied(0, 0, 0, 90),
                            );
                            let bar_rect = egui::Rect::from_min_size(
                                pos2(vrect.left(), vrect.bottom() - 3.0),
                                Vec2::new(vrect.width(), 3.0),
                            );
                            let t = (ui.ctx().input(|i| i.time) as f32 * 1.4).fract();
                            let seg_w = vrect.width() * 0.35;
                            let seg_x = vrect.left() + t * (vrect.width() + seg_w) - seg_w;
                            let clipped = egui::Rect::from_min_max(
                                pos2(seg_x.max(bar_rect.left()), bar_rect.top()),
                                pos2((seg_x + seg_w).min(bar_rect.right()), bar_rect.bottom()),
                            );
                            if clipped.width() > 1.0 {
                                p.rect_filled(clipped, CornerRadius::ZERO, accent);
                            }
                            ui.ctx().request_repaint();
                        }
                    }
                    if vresp.double_clicked() {
                        intents.push(UiIntent::ToggleVideoFullscreen);
                    } else if vresp.clicked() {
                        intents.push(UiIntent::TogglePlayPause);
                    }

                    // YouTube-style hover overlay on the 16:9 video canvas (Play/Pause, Quality badge + selector, Fullscreen!)
                    let pointer_in_video = ui.ctx().input(|i| {
                        i.pointer
                            .hover_pos()
                            .map(|pt| vrect.contains(pt))
                            .unwrap_or(false)
                    });
                    if pointer_in_video || *v.video_quality_menu_open || !v.is_playing {
                        let bar_h = 44.0_f32;
                        let bar_rect = egui::Rect::from_min_max(
                            pos2(vrect.left(), vrect.bottom() - bar_h),
                            vrect.max,
                        );
                        p.rect_filled(
                            bar_rect,
                            CornerRadius {
                                nw: 0,
                                ne: 0,
                                sw: 8,
                                se: 8,
                            },
                            Color32::from_rgba_premultiplied(0, 0, 0, 175),
                        );

                        // Left: Play/Pause button
                        let pp_rect = egui::Rect::from_center_size(
                            pos2(bar_rect.left() + 24.0, bar_rect.center().y),
                            Vec2::splat(32.0),
                        );
                        let pp_resp = ui.interact(pp_rect, ui.id().with("vid_ov_pp"), Sense::click());
                        if pp_resp.hovered() {
                            p.circle_filled(pp_rect.center(), 15.0, Color32::from_rgba_unmultiplied(255, 255, 255, 36));
                        }
                        paint_icon(
                            p,
                            pp_rect.center(),
                            15.0,
                            if v.is_playing { Icon::Pause } else { Icon::Play },
                            Color32::WHITE,
                        );
                        if pp_resp.clicked() {
                            intents.push(UiIntent::TogglePlayPause);
                        }

                        // Right: Fullscreen button
                        let fs_rect = egui::Rect::from_center_size(
                            pos2(bar_rect.right() - 24.0, bar_rect.center().y),
                            Vec2::splat(32.0),
                        );
                        let fs_resp = ui
                            .interact(fs_rect, ui.id().with("vid_ov_fs"), Sense::click())
                            .on_hover_text("Fullscreen (F)");
                        if fs_resp.hovered() {
                            p.circle_filled(fs_rect.center(), 15.0, Color32::from_rgba_unmultiplied(255, 255, 255, 36));
                        }
                        paint_icon(p, fs_rect.center(), 15.0, Icon::Fullscreen, Color32::WHITE);
                        if fs_resp.clicked() {
                            *v.video_quality_menu_open = false;
                            intents.push(UiIntent::ToggleVideoFullscreen);
                        }

                        // Quality badge pill right next to Fullscreen button (e.g. `4K`, `1440p`, `1080p`, `720p`)
                        let badge_label = v
                            .video_active_info
                            .map(|info| info.badge.clone())
                            .unwrap_or_else(|| VideoQuality::short_badge(v.settings.video_quality.max_height()));
                        let q_rect = egui::Rect::from_center_size(
                            pos2(fs_rect.left() - 34.0, bar_rect.center().y),
                            Vec2::new(54.0, 24.0),
                        );
                        let q_resp = ui
                            .interact(q_rect, ui.id().with("vid_ov_qual"), Sense::click())
                            .on_hover_text("Video quality (up to 4K)");
                        p.rect_filled(
                            q_rect,
                            CornerRadius::same(12),
                            if q_resp.hovered() || *v.video_quality_menu_open {
                                Color32::from_rgb(56, 56, 56)
                            } else {
                                Color32::from_rgb(34, 34, 34)
                            },
                        );
                        p.rect_stroke(
                            q_rect,
                            CornerRadius::same(12),
                            Stroke::new(1.0_f32, Color32::from_rgb(88, 88, 88)),
                            egui::StrokeKind::Inside,
                        );
                        p.text(
                            q_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            &badge_label,
                            egui::FontId::proportional(11.5),
                            Color32::WHITE,
                        );
                        if q_resp.clicked() {
                            *v.video_quality_menu_open = !*v.video_quality_menu_open;
                        }

                        if *v.video_quality_menu_open {
                            let ctx = ui.ctx().clone();
                            let menu_w = 164.0_f32;
                            let menu_x = (q_rect.right() - menu_w).max(12.0);
                            let menu_y = (q_rect.top() - 208.0).max(68.0);
                            let area = egui::Area::new(egui::Id::new("ytm_video_quality_popup"))
                                .order(egui::Order::Tooltip)
                                .fixed_pos(pos2(menu_x, menu_y))
                                .show(&ctx, |ui| {
                                    Frame::new()
                                        .fill(Color32::from_rgb(28, 28, 28))
                                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(58, 58, 58)))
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
                                                let available = q == VideoQuality::Auto
                                                    || v.video_available_heights.is_empty()
                                                    || v.video_available_heights.iter().any(|&h| h >= q.max_height().saturating_sub(80));
                                                if !available {
                                                    continue;
                                                }
                                                let sel = v.settings.video_quality == q;
                                                let row = ui.add(
                                                    egui::Button::new(
                                                        RichText::new(if sel {
                                                            format!("✓  {}", q.label())
                                                        } else {
                                                            format!("    {}", q.label())
                                                        })
                                                        .size(12.5)
                                                        .color(if sel { Color32::WHITE } else { TEXT_SECONDARY }),
                                                    )
                                                    .fill(Color32::TRANSPARENT)
                                                    .min_size(Vec2::new(menu_w - 16.0, 28.0)),
                                                );
                                                if row.clicked() {
                                                    *v.video_quality_menu_open = false;
                                                    intents.push(UiIntent::SetVideoQuality(q));
                                                }
                                            }
                                        });
                                });
                            if ctx.input(|i| i.pointer.any_pressed()) {
                                if let Some(pt) = ctx.input(|i| i.pointer.interact_pos()) {
                                    if !q_rect.contains(pt) && !area.response.rect.contains(pt) {
                                        *v.video_quality_menu_open = false;
                                    }
                                }
                            }
                        }
                    }
                } else {
                    let art_sz = (left_w - 64.0).clamp(220.0, 380.0);
                    ui.add_space(((ui.available_height() - art_sz - 76.0) * 0.40).max(16.0));
                    if let Some(track) = v.current_track {
                        let tex = v.images.get_or_load_hi_res(
                            track.local_thumb_path.as_deref(),
                            track.thumbnail_url.as_deref(),
                        );
                        draw_thumb(ui, tex.as_ref(), Vec2::splat(art_sz), 14, accent, false);
                        ui.add_space(16.0);
                        ui.label(RichText::new(&track.title).size(20.0).strong().color(TEXT_PRIMARY));
                        ui.add_space(2.0);
                        ui.label(RichText::new(track.artist_display()).size(14.0).color(TEXT_SECONDARY));
                    } else {
                        draw_thumb(ui, None, Vec2::splat(art_sz), 14, accent, false);
                        ui.add_space(14.0);
                        ui.label(RichText::new("No song playing").size(16.0).color(TEXT_MUTED));
                    }
                }
            },
        );

        ui.add_space(20.0);

        // Right: UP NEXT | LYRICS | RELATED tabbed panel (exact desktop music.youtube.com!)
        ui.vertical(|ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                for (tab, label, tab_w) in [
                    (PlayerOverlayTab::UpNext, "UP NEXT", 84.0_f32),
                    (PlayerOverlayTab::Lyrics, "LYRICS", 76.0_f32),
                    (PlayerOverlayTab::Related, "RELATED", 84.0_f32),
                ] {
                    let active = *v.player_overlay_tab == tab;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(tab_w, 32.0), Sense::click());
                    let text_col = if active {
                        Color32::WHITE
                    } else if resp.hovered() {
                        TEXT_PRIMARY
                    } else {
                        TEXT_SECONDARY
                    };
                    ui.painter().text(
                        pos2(rect.center().x, rect.center().y - 2.0),
                        egui::Align2::CENTER_CENTER,
                        label,
                        egui::FontId::proportional(13.5),
                        text_col,
                    );
                    if active {
                        ui.painter().line_segment(
                            [pos2(rect.left(), rect.bottom()), pos2(rect.right(), rect.bottom())],
                            Stroke::new(2.0_f32, Color32::WHITE),
                        );
                    }
                    if resp.clicked() {
                        *v.player_overlay_tab = tab;
                        if tab == PlayerOverlayTab::Lyrics {
                            intents.push(UiIntent::RefreshLyrics);
                        } else if tab == PlayerOverlayTab::Related {
                            intents.push(UiIntent::RefreshRelated);
                        }
                    }
                    ui.add_space(10.0);
                }
            });
            ui.painter().line_segment(
                [
                    pos2(ui.min_rect().left(), ui.cursor().top()),
                    pos2(ui.max_rect().right(), ui.cursor().top()),
                ],
                Stroke::new(1.0_f32, Color32::from_rgb(44, 44, 44)),
            );
            ui.add_space(10.0);

            if *v.player_overlay_tab == PlayerOverlayTab::Related {
                if v.current_track.is_none() {
                    ui.add_space(24.0);
                    ui.label(RichText::new("Play a song to view related music").size(15.0).color(TEXT_MUTED));
                    return;
                }
                if v.related_loading {
                    ScrollArea::vertical().drag_to_scroll(false)
                        .id_salt("ytm_related_skel_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            render_skeleton_shelves(ui, 2);
                        });
                    return;
                }
                let Some(rel) = v.current_related else {
                    ui.add_space(24.0);
                    let msg = if v.settings.offline_mode {
                        "Related tracks are unavailable while offline"
                    } else {
                        "No related recommendations available for this song"
                    };
                    ui.label(RichText::new(msg).size(15.0).color(TEXT_SECONDARY));
                    return;
                };

                ScrollArea::vertical().drag_to_scroll(false)
                    .id_salt(("ytm_related_scroll", &rel.video_id))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        render_shelves_list(
                            ui,
                            &rel.shelves,
                            "related_shelf",
                            accent,
                            v.images,
                            intents,
                        );
                        if let Some(ref desc) = rel.about_description {
                            ui.label(
                                RichText::new(
                                    rel.about_title.as_deref().unwrap_or("About the artist"),
                                )
                                .size(22.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                            );
                            ui.add_space(8.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(desc).size(13.5).color(TEXT_SECONDARY),
                                )
                                .wrap(),
                            );
                            if let Some(ref src) = rel.about_source {
                                ui.add_space(8.0);
                                ui.label(RichText::new(src).size(12.0).color(TEXT_MUTED));
                            }
                            ui.add_space(20.0);
                        }
                    });
                return;
            }

            if *v.player_overlay_tab == PlayerOverlayTab::Lyrics {
                let Some(track) = v.current_track else {
                    ui.add_space(24.0);
                    ui.label(RichText::new("Play a song to view lyrics").size(15.0).color(TEXT_MUTED));
                    return;
                };

                if v.lyrics_loading {
                    ScrollArea::vertical().drag_to_scroll(false)
                        .id_salt("ytm_lyrics_skel_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add_space(8.0);
                            render_skeleton_lyrics(ui);
                        });
                    return;
                }

                let Some(lyrics) = v.current_lyrics else {
                    ui.add_space(24.0);
                    let msg = if v.settings.offline_mode {
                        "Lyrics are unavailable while offline"
                    } else {
                        "Lyrics aren't available for this song"
                    };
                    ui.label(RichText::new(msg).size(15.0).color(TEXT_SECONDARY));
                    return;
                };

                ScrollArea::vertical().drag_to_scroll(false)
                    .id_salt(("ytm_lyrics_scroll", &track.video_id))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(6.0);
                        if !lyrics.synced_lines.is_empty() {
                            let pos_ms = (v.playback_pos_secs.max(0.0) * 1000.0) as u64;
                            let active_idx = lyrics
                                .synced_lines
                                .iter()
                                .rposition(|l| l.start_ms <= pos_ms);

                            for (idx, line) in lyrics.synced_lines.iter().enumerate() {
                                let is_active = active_idx == Some(idx);
                                let font_sz = if is_active { 18.0 } else { 15.5 };
                                let col = if is_active {
                                    Color32::WHITE
                                } else {
                                    Color32::from_rgb(142, 142, 142)
                                };
                                let mut rt = RichText::new(&line.text).size(font_sz).color(col);
                                if is_active {
                                    rt = rt.strong();
                                }
                                let resp = ui.add(
                                    egui::Label::new(rt).wrap().sense(Sense::click()),
                                );
                                if resp.clicked() {
                                    intents.push(UiIntent::SeekTo(line.start_ms as f64 / 1000.0));
                                }
                                ui.add_space(10.0);
                            }
                        } else if let Some(ref text) = lyrics.plain_text {
                            for line in text.lines() {
                                let trimmed = line.trim();
                                if trimmed.is_empty() {
                                    ui.add_space(14.0);
                                } else {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(trimmed)
                                                .size(15.5)
                                                .color(Color32::from_rgb(238, 238, 238)),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                    ui.add_space(5.0);
                                }
                            }
                        }

                        if let Some(ref src) = lyrics.source {
                            ui.add_space(20.0);
                            ui.label(RichText::new(src).size(12.5).color(TEXT_MUTED));
                        }
                        ui.add_space(24.0);
                    });
                return;
            }

            // UP NEXT header: `Playing from` + source label on left, white `Save` pill + Autoplay + Clear on right!
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Playing from").size(12.0).color(TEXT_SECONDARY));
                    ui.label(
                        RichText::new(v.queue_source_label)
                            .size(14.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !v.queue.is_empty() && !v.settings.offline_mode {
                        let save_btn = egui::Button::new(
                            RichText::new("≡+  Save").size(12.5).strong().color(Color32::BLACK),
                        )
                        .fill(Color32::WHITE)
                        .corner_radius(CornerRadius::same(16))
                        .min_size(Vec2::new(72.0, 30.0));
                        if ui.add(save_btn).clicked() {
                            intents.push(UiIntent::OpenSaveToPlaylist(v.queue.to_vec()));
                        }
                    }
                    if !v.queue.is_empty() && ui.small_button("Clear").clicked() {
                        intents.push(UiIntent::ClearQueue);
                    }
                    if ui.checkbox(&mut v.settings.auto_radio, "Autoplay").changed() {
                        intents.push(UiIntent::SettingsChanged);
                    }
                });
            });
            ui.add_space(8.0);

            if v.queue.is_empty() {
                ui.label(RichText::new("Queue is empty").color(TEXT_MUTED));
                return;
            }

            ScrollArea::vertical().drag_to_scroll(false)
                .id_salt("up_next_rows_scroll")
                .auto_shrink([false, false])
                .show_rows(ui, 54.0, v.queue.len(), |ui, row_range| {
                for i in row_range {
                    let track = &v.queue[i];
                    let is_cur = v.queue_index == Some(i);
                    let bg = if is_cur {
                        Color32::from_rgba_premultiplied(16, 16, 16, 16)
                    } else {
                        Color32::TRANSPARENT
                    };
                    Frame::new()
                        .fill(bg)
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let tex = v.images.get_or_load_row(
                                    track.local_thumb_path.as_deref(),
                                    track.thumbnail_url.as_deref(),
                                );
                                let art_resp = draw_thumb(ui, tex.as_ref(), Vec2::splat(40.0), 8, accent, !is_cur);
                                if is_cur {
                                    ui.painter().rect_filled(
                                        art_resp.rect,
                                        CornerRadius::same(8),
                                        Color32::from_rgba_premultiplied(0, 0, 0, 140),
                                    );
                                    paint_icon(
                                        ui.painter(),
                                        art_resp.rect.center(),
                                        15.0,
                                        Icon::VolumeHigh,
                                        Color32::WHITE,
                                    );
                                }
                                if art_resp.clicked() {
                                    intents.push(UiIntent::JumpQueue(i));
                                }
                                ui.add_space(4.0);
                                let w = (ui.available_width() - 120.0).max(100.0);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(w, 40.0),
                                    egui::Layout::top_down(egui::Align::LEFT),
                                    |ui| {
                                        if ui
                                            .add(
                                                egui::Label::new(
                                                    RichText::new(&track.title)
                                                        .size(13.5)
                                                        .strong()
                                                        .color(if is_cur { Color32::WHITE } else { TEXT_PRIMARY }),
                                                )
                                                .truncate()
                                                .sense(Sense::click()),
                                            )
                                            .clicked()
                                        {
                                            intents.push(UiIntent::JumpQueue(i));
                                        }
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(track.artist_display())
                                                    .size(12.0)
                                                    .color(TEXT_SECONDARY),
                                            )
                                            .truncate(),
                                        );
                                    },
                                );
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if icon_button(ui, Icon::Close, 11.0, 22.0, TEXT_MUTED, Color32::WHITE, "Remove").clicked() {
                                        intents.push(UiIntent::RemoveQueueAt(i));
                                    }
                                    if i + 1 < v.queue.len()
                                        && icon_button(ui, Icon::ChevronDown, 12.0, 22.0, TEXT_MUTED, Color32::WHITE, "Move down").clicked()
                                    {
                                        intents.push(UiIntent::MoveQueue { from: i, to: i + 1 });
                                    }
                                    if i > 0
                                        && icon_button(ui, Icon::ChevronUp, 12.0, 22.0, TEXT_MUTED, Color32::WHITE, "Move up").clicked()
                                    {
                                        intents.push(UiIntent::MoveQueue { from: i, to: i - 1 });
                                    }
                                    ui.label(
                                        RichText::new(track.duration_display())
                                            .size(12.0)
                                            .color(TEXT_MUTED),
                                    );
                                });
                            });
                        });
                }
            });
        });
    });
}

pub fn render_settings(ui: &mut Ui, v: &mut ViewCtx<'_>, intents: &mut Vec<UiIntent>) {
    let accent = accent_color(v.settings.accent);
    ui.label(RichText::new("Settings").size(26.0).strong().color(TEXT_PRIMARY));
    ui.add_space(12.0);

    ui.horizontal_wrapped(|ui| {
        for (tab, label) in [
            (SettingsSubTab::Account, "Account"),
            (SettingsSubTab::PlaybackOffline, "Playback & Downloads"),
            (SettingsSubTab::PopupNotification, "Notifications"),
            (SettingsSubTab::Keybinds, "Keybinds"),
            (SettingsSubTab::Appearance, "Appearance"),
        ] {
            let sel = *v.settings_subtab == tab;
            let btn = egui::Button::new(
                RichText::new(label)
                    .size(13.0)
                    .color(if sel { Color32::BLACK } else { TEXT_PRIMARY }),
            )
            .fill(if sel { Color32::WHITE } else { BG_CHIP })
            .corner_radius(CornerRadius::same(16))
            .min_size(Vec2::new(0.0, 32.0));
            if ui.add(btn).clicked() {
                *v.settings_subtab = tab;
            }
        }
    });
    ui.add_space(16.0);

    ScrollArea::vertical().drag_to_scroll(false).auto_shrink([false, false]).show(ui, |ui| match *v.settings_subtab {
        SettingsSubTab::Account => {
            Frame::new()
                .fill(BG_SURFACE)
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    ui.label(RichText::new("YouTube Music account").size(16.5).strong());
                    ui.add_space(8.0);

                    if let Some(ref acct) = v.settings.account_info {
                        ui.horizontal(|ui| {
                            let av = v.images.get_or_load(None, acct.avatar_url.as_deref());
                            draw_thumb(ui, av.as_ref(), Vec2::splat(48.0), 24, accent, false);
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&acct.name).size(15.5).strong());
                                if let Some(ref h) = acct.handle {
                                    ui.label(RichText::new(h).color(TEXT_SECONDARY));
                                }
                                if let Some(ref em) = acct.email {
                                    ui.label(RichText::new(em).size(12.0).color(TEXT_MUTED));
                                }
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ytm_outline_pill_btn(ui, "Sign out").clicked() {
                                    intents.push(UiIntent::SignOut);
                                }
                            });
                        });
                    } else {
                        ui.horizontal(|ui| {
                            draw_ytm_logo(ui, 36.0);
                            ui.add_space(10.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new("Sign in to YouTube Music").size(16.0).strong());
                                ui.label(
                                    RichText::new("Access your Liked Music, playlists, personalized Home, and listening history.")
                                        .size(13.0)
                                        .color(TEXT_SECONDARY),
                                );
                            });
                        });
                        ui.add_space(14.0);

                        if v.auth_busy {
                            ui.horizontal(|ui| {
                                skeleton_rect(ui, Vec2::new(180.0, 14.0), 7, 0.0);
                                ui.add_space(10.0);
                                if ytm_outline_pill_btn(ui, "Cancel").clicked() {
                                    intents.push(UiIntent::CancelGoogleSignIn);
                                }
                            });
                        } else if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Sign in with Google")
                                        .size(14.0)
                                        .strong()
                                        .color(Color32::BLACK),
                                )
                                .fill(Color32::WHITE)
                                .corner_radius(CornerRadius::same(18))
                                .min_size(Vec2::new(168.0, 38.0)),
                            )
                            .clicked()
                        {
                            intents.push(UiIntent::StartGoogleSignIn);
                        }
                    }

                    if let Some((ok, msg)) = v.auth_status_msg {
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(msg)
                                .size(12.5)
                                .color(if *ok { GREEN_OFFLINE } else { AMBER_WARN }),
                        );
                    }
                });
        }

        SettingsSubTab::PlaybackOffline => {
            Frame::new()
                .fill(BG_SURFACE)
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    ui.label(RichText::new("Playback").size(16.5).strong());
                    ui.add_space(8.0);

                    ui.horizontal(|ui| {
                        ui.label("Audio quality:");
                        egui::ComboBox::from_id_salt("audio_quality")
                            .selected_text(v.settings.audio_quality.label())
                            .show_ui(ui, |ui| {
                                for q in [AudioQuality::High, AudioQuality::Medium, AudioQuality::Low] {
                                    if ui.selectable_value(&mut v.settings.audio_quality, q, q.label()).changed() {
                                        intents.push(UiIntent::SettingsChanged);
                                    }
                                }
                            });
                    });

                    ui.horizontal(|ui| {
                        ui.label("Video quality:");
                        egui::ComboBox::from_id_salt("video_quality")
                            .selected_text(v.settings.video_quality.label())
                            .show_ui(ui, |ui| {
                                for q in [
                                    VideoQuality::Auto,
                                    VideoQuality::Uhd2160p,
                                    VideoQuality::Qhd1440p,
                                    VideoQuality::Fhd1080p,
                                    VideoQuality::Hd720p,
                                    VideoQuality::Sd480p,
                                ] {
                                    if ui.selectable_value(&mut v.settings.video_quality, q, q.label()).changed() {
                                        intents.push(UiIntent::SetVideoQuality(q));
                                    }
                                }
                            });
                    });

                    if ui.checkbox(&mut v.settings.normalize_loudness, "Volume normalization").changed() {
                        intents.push(UiIntent::SettingsChanged);
                    }
                    if ui.checkbox(&mut v.settings.auto_radio, "Autoplay similar songs when queue ends").changed() {
                        intents.push(UiIntent::SettingsChanged);
                    }
                    if ui.checkbox(&mut v.settings.prefer_m4a_downloads, "Prefer M4A format for downloads").changed() {
                        intents.push(UiIntent::SettingsChanged);
                    }

                    ui.add_space(14.0);
                    ui.separator();
                    ui.add_space(12.0);

                    ui.label(RichText::new("Offline downloads").size(16.5).strong());
                    ui.add_space(6.0);
                    let mut off = v.settings.offline_mode;
                    if ui.checkbox(&mut off, "Offline mode").changed() {
                        intents.push(UiIntent::ToggleOfflineMode(off));
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [(ui.available_width() - 180.0).max(200.0), 30.0],
                            egui::TextEdit::singleline(v.download_dir_draft),
                        );
                        if ui.button("Apply").clicked() {
                            intents.push(UiIntent::ApplyDownloadDir(v.download_dir_draft.clone()));
                        }
                        if ui.button("Open").clicked() {
                            open_in_shell(&v.settings.download_dir.to_string_lossy());
                        }
                    });
                });
        }

        SettingsSubTab::PopupNotification => {
            Frame::new()
                .fill(BG_SURFACE)
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Now-playing popup").size(16.5).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ytm_white_pill_btn(ui, "Preview").clicked() {
                                intents.push(UiIntent::TestPopup);
                            }
                        });
                    });
                    ui.add_space(8.0);

                    let mut changed = false;
                    changed |= ui
                        .checkbox(&mut v.settings.popup.enabled, "Show popup when changing songs")
                        .changed();
                    changed |= ui
                        .checkbox(&mut v.settings.popup.show_controls, "Show playback controls on popup")
                        .changed();
                    changed |= ui
                        .checkbox(&mut v.settings.popup.only_when_unfocused, "Only show when app is in background")
                        .changed();

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Position:");
                        egui::ComboBox::from_id_salt("popup_pos")
                            .selected_text(v.settings.popup.position.label())
                            .show_ui(ui, |ui| {
                                for pos in PopupPosition::ALL {
                                    if ui.selectable_value(&mut v.settings.popup.position, *pos, pos.label()).changed() {
                                        changed = true;
                                    }
                                }
                            });
                    });

                    ui.horizontal(|ui| {
                        ui.label("Duration (seconds):");
                        changed |= ui
                            .add(egui::Slider::new(&mut v.settings.popup.duration_secs, 2.0..=15.0).step_by(0.5))
                            .changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label("Opacity:");
                        changed |= ui
                            .add(egui::Slider::new(&mut v.settings.popup.opacity, 0.60..=1.0).step_by(0.02))
                            .changed();
                    });

                    if changed {
                        intents.push(UiIntent::SettingsChanged);
                    }

                    ui.add_space(16.0);
                    ui.separator();
                    ui.add_space(12.0);

                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Discord Rich Presence").size(16.5).strong());
                        ui.add_space(8.0);
                        if !v.settings.discord_rpc_enabled {
                            badge_pill(ui, "Off", TEXT_MUTED);
                        } else if v.discord_connected {
                            badge_pill(ui, "Connected", GREEN_OFFLINE);
                        } else {
                            badge_pill(ui, "Waiting for Discord", AMBER_WARN);
                        }
                    });
                    ui.add_space(6.0);

                    let mut rpc_changed = false;
                    rpc_changed |= ui
                        .checkbox(
                            &mut v.settings.discord_rpc_enabled,
                            "Show currently playing song on Discord",
                        )
                        .changed();
                    rpc_changed |= ui
                        .checkbox(
                            &mut v.settings.discord_rpc_show_buttons,
                            "Include \"Listen on YouTube Music\" link button",
                        )
                        .changed();

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Custom Application ID (optional):").size(12.5).color(TEXT_SECONDARY));
                        let resp = ui.add_sized(
                            [210.0, 28.0],
                            egui::TextEdit::singleline(&mut v.settings.discord_rpc_client_id)
                                .hint_text("Default YouTube Music ID"),
                        );
                        if resp.lost_focus() {
                            rpc_changed = true;
                        }
                    });

                    if rpc_changed {
                        intents.push(UiIntent::DiscordRpcChanged);
                    }
                });
        }

        SettingsSubTab::Keybinds => {
            Frame::new()
                .fill(BG_SURFACE)
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Media keybinds").size(16.5).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ytm_outline_pill_btn(ui, "Reset").clicked() {
                                intents.push(UiIntent::ResetDefaultKeybinds);
                            }
                        });
                    });
                    ui.add_space(6.0);

                    if ui
                        .checkbox(&mut v.settings.global_keybinds_enabled, "Enable global hotkeys")
                        .changed()
                    {
                        intents.push(UiIntent::HotkeysChanged);
                    }

                    if !v.hotkey_report.conflicts.is_empty() {
                        ui.add_space(6.0);
                        for (act, reason) in &v.hotkey_report.conflicts {
                            ui.label(
                                RichText::new(format!("{}: {reason}", act.label()))
                                    .size(12.0)
                                    .color(AMBER_WARN),
                            );
                        }
                    }

                    if let Some(rec) = v.recording_keybind {
                        ui.add_space(8.0);
                        Frame::new()
                            .fill(Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 36))
                            .stroke(Stroke::new(1.0_f32, accent))
                            .corner_radius(CornerRadius::same(12))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "Press keys for \"{}\" (Esc to cancel)...",
                                            rec.label()
                                        ))
                                        .strong(),
                                    );
                                    if ui.button("Cancel").clicked() {
                                        intents.push(UiIntent::CancelRecordingKeybind);
                                    }
                                });
                            });
                    }

                    ui.add_space(10.0);
                    for &action in KeybindAction::ALL {
                        let entry = v.settings.keybinds.entry(action).or_insert_with(|| {
                            crate::config::KeybindEntry {
                                enabled: false,
                                combo: None,
                            }
                        });

                        let is_recording = v.recording_keybind == Some(action);
                        let mut toggled = false;

                        Frame::new()
                            .fill(Color32::from_rgb(16, 16, 16))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    if ui.checkbox(&mut entry.enabled, "").changed() {
                                        toggled = true;
                                    }
                                    ui.label(RichText::new(action.label()).size(13.5));

                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.small_button("Clear").clicked() {
                                            intents.push(UiIntent::ClearKeybind(action));
                                        }
                                        let rec_btn = egui::Button::new(if is_recording {
                                            "Press keys..."
                                        } else {
                                            "Bind"
                                        })
                                        .small()
                                        .fill(if is_recording { accent } else { BG_CHIP });
                                        if ui.add(rec_btn).clicked() {
                                            if is_recording {
                                                intents.push(UiIntent::CancelRecordingKeybind);
                                            } else {
                                                intents.push(UiIntent::StartRecordingKeybind(action));
                                            }
                                        }
                                        let combo_txt = entry
                                            .combo
                                            .as_ref()
                                            .map(|c| c.display())
                                            .unwrap_or_else(|| "None".to_string());
                                        badge_pill(
                                            ui,
                                            &combo_txt,
                                            if entry.enabled && entry.combo.is_some() {
                                                TEXT_PRIMARY
                                            } else {
                                                TEXT_MUTED
                                            },
                                        );
                                    });
                                });
                            });
                        ui.add_space(4.0);

                        if toggled {
                            intents.push(UiIntent::HotkeysChanged);
                        }
                    }
                });
        }

        SettingsSubTab::Appearance => {
            Frame::new()
                .fill(BG_SURFACE)
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    ui.label(RichText::new("Appearance & window").size(16.5).strong());
                    ui.add_space(8.0);

                    let mut changed = false;
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Accent:");
                        for &theme in AccentTheme::ALL {
                            let c = accent_color(theme);
                            let sel = v.settings.accent == theme;
                            let btn = egui::Button::new(
                                RichText::new(theme.label())
                                    .color(if sel { Color32::WHITE } else { TEXT_PRIMARY }),
                            )
                            .fill(if sel { c } else { BG_CHIP })
                            .stroke(Stroke::new(1.2_f32, c));
                            if ui.add(btn).clicked() {
                                v.settings.accent = theme;
                                changed = true;
                            }
                        }
                    });

                    ui.add_space(8.0);
                    changed |= ui.checkbox(&mut v.settings.compact_mode, "Compact track rows").changed();
                    changed |= ui.checkbox(&mut v.settings.minimize_to_tray, "Minimize to system tray on close").changed();

                    ui.horizontal(|ui| {
                        ui.label("Artwork cache limit (MB):");
                        changed |= ui
                            .add(egui::Slider::new(&mut v.settings.max_thumbnail_cache_mb, 8..=96))
                            .changed();
                    });

                    if changed {
                        intents.push(UiIntent::SettingsChanged);
                    }

                    ui.add_space(16.0);
                    ui.separator();
                    ui.add_space(12.0);

                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Discord Rich Presence").size(16.5).strong());
                        ui.add_space(8.0);
                        if !v.settings.discord_rpc_enabled {
                            badge_pill(ui, "Off", TEXT_MUTED);
                        } else if v.discord_connected {
                            badge_pill(ui, "Connected", GREEN_OFFLINE);
                        } else {
                            badge_pill(ui, "Waiting for Discord", AMBER_WARN);
                        }
                    });
                    ui.add_space(6.0);

                    let mut rpc_changed = false;
                    rpc_changed |= ui
                        .checkbox(
                            &mut v.settings.discord_rpc_enabled,
                            "Show currently playing song on Discord",
                        )
                        .changed();
                    rpc_changed |= ui
                        .checkbox(
                            &mut v.settings.discord_rpc_show_buttons,
                            "Include \"Listen on YouTube Music\" link button",
                        )
                        .changed();

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Custom Application ID (optional):").size(12.5).color(TEXT_SECONDARY));
                        let resp = ui.add_sized(
                            [210.0, 28.0],
                            egui::TextEdit::singleline(&mut v.settings.discord_rpc_client_id)
                                .hint_text("Default YouTube Music ID"),
                        );
                        if resp.lost_focus() {
                            rpc_changed = true;
                        }
                    });

                    if rpc_changed {
                        intents.push(UiIntent::DiscordRpcChanged);
                    }
                });
        }
    });
}

/// Sidebar row matching exact YouTube Music desktop navigation pill styling.
pub fn sidebar_nav_item(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    active: bool,
    collapsed: bool,
) -> egui::Response {
    let h = if collapsed { 48.0 } else { 42.0 };
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let bg = if active {
        Color32::from_rgb(29, 29, 29)
    } else if resp.hovered() {
        Color32::from_rgb(22, 22, 22)
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, CornerRadius::same(12), bg);
    }

    let col = if active || resp.hovered() {
        TEXT_PRIMARY
    } else {
        TEXT_SECONDARY
    };

    if collapsed {
        let ic = egui::pos2(rect.center().x, rect.center().y - 6.0);
        paint_icon(ui.painter(), ic, 18.0, icon, col);
        ui.painter().text(
            egui::pos2(rect.center().x, rect.bottom() - 10.0),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(9.5),
            col,
        );
    } else {
        let ic = egui::pos2(rect.left() + 22.0, rect.center().y);
        paint_icon(ui.painter(), ic, 18.0, icon, col);
        ui.painter().text(
            egui::pos2(rect.left() + 48.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(14.5),
            col,
        );
    }

    resp
}

/// Sidebar playlist shortcut item (exact YTM left sidebar playlist list with hover white circular Play button!).
/// Returns `(row_clicked, play_button_clicked)`.
pub fn sidebar_playlist_item(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    active: bool,
) -> (bool, bool) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::click());
    let hovered = resp.hovered() || ui.rect_contains_pointer(rect);
    let bg = if active {
        Color32::from_rgb(29, 29, 29)
    } else if hovered {
        Color32::from_rgb(22, 22, 22)
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, CornerRadius::same(10), bg);
    }

    let play_reserve = if hovered { 38.0 } else { 0.0 };
    let max_chars = ((w - 24.0 - play_reserve) / 7.2).max(10.0) as usize;
    let t_disp = truncate_str(title, max_chars);
    let s_disp = truncate_str(subtitle, max_chars + 4);

    ui.painter().text(
        egui::pos2(rect.left() + 12.0, rect.top() + 15.0),
        egui::Align2::LEFT_CENTER,
        t_disp,
        egui::FontId::proportional(13.5),
        TEXT_PRIMARY,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 12.0, rect.top() + 33.0),
        egui::Align2::LEFT_CENTER,
        s_disp,
        egui::FontId::proportional(11.5),
        TEXT_MUTED,
    );

    let mut play_clicked = false;
    if hovered {
        let play_c = pos2(rect.right() - 20.0, rect.center().y);
        let play_r = egui::Rect::from_center_size(play_c, Vec2::splat(26.0));
        let pr = ui.interact(play_r, ui.id().with(("sb_pl_play", title)), Sense::click());
        ui.painter().circle_filled(
            play_c,
            12.0,
            if pr.hovered() {
                Color32::from_rgb(235, 235, 235)
            } else {
                Color32::WHITE
            },
        );
        paint_icon(ui.painter(), play_c, 11.0, Icon::Play, Color32::BLACK);
        if pr.clicked() {
            play_clicked = true;
        }
    }

    (resp.clicked() && !play_clicked, play_clicked)
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
