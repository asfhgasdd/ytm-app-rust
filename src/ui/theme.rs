use crate::config::AccentTheme;
use crate::images::ImageCache;
use crate::model::{DownloadStatus, Track};
use crate::ui::icons::{icon_button, paint_icon, Icon};
use egui::{
    pos2, Color32, Context, CornerRadius, FontDefinitions, FontFamily, Frame, Margin,
    Rect, Response, RichText, Sense, Stroke, Style, TextureHandle, Ui, Vec2, Visuals,
};
use std::sync::Arc;

// Exact YouTube Music desktop website dark palette
pub const BG_CANVAS: Color32 = Color32::from_rgb(3, 3, 3); // #030303
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(3, 3, 3); // #030303
pub const BG_SURFACE: Color32 = Color32::from_rgb(24, 24, 24); // #181818
pub const BG_PLAYER: Color32 = Color32::from_rgb(33, 33, 33); // #212121 (exact YTM bottom bar)
pub const BG_SEARCH: Color32 = Color32::from_rgb(33, 33, 33); // #212121 search input
pub const BG_CHIP: Color32 = Color32::from_rgb(29, 29, 29); // rgba(255,255,255,0.10) over #030303
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(38, 38, 38); // rgba(255,255,255,0.14)
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(255, 255, 255); // #FFFFFF
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(170, 170, 170); // #AAAAAA
pub const TEXT_MUTED: Color32 = Color32::from_rgb(113, 113, 113); // #717171
pub const GREEN_OFFLINE: Color32 = Color32::from_rgb(43, 166, 64);
pub const AMBER_WARN: Color32 = Color32::from_rgb(245, 166, 35);

pub fn accent_color(theme: AccentTheme) -> Color32 {
    let [r, g, b] = theme.rgb();
    Color32::from_rgb(r, g, b)
}

pub fn configure_egui(ctx: &Context, accent: AccentTheme) {
    let mut fonts = FontDefinitions::default();

    // Zero-copy share of `Arc<FontData>` from `FontVault`
    let mut insert_idx = 0usize;
    for entry in crate::fonts::global_font_vault().entries() {
        fonts
            .font_data
            .insert(entry.name.to_string(), Arc::clone(&entry.data));

        let prop = fonts.families.entry(FontFamily::Proportional).or_default();
        let pos = insert_idx.min(prop.len());
        prop.insert(pos, entry.name.to_string());
        insert_idx += 1;
    }

    ctx.set_fonts(fonts);
    apply_accent_visuals(ctx, accent);
}

pub fn apply_accent_visuals(ctx: &Context, accent: AccentTheme) {
    let acc = accent_color(accent);
    let mut style = Style::default();
    let mut v = Visuals::dark();
    v.dark_mode = true;
    v.panel_fill = BG_CANVAS;
    v.window_fill = BG_SURFACE;
    v.extreme_bg_color = Color32::from_rgb(18, 18, 18);
    v.faint_bg_color = Color32::from_rgb(20, 20, 20);
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(acc.r(), acc.g(), acc.b(), 80);
    v.selection.stroke = Stroke::new(1.0_f32, acc);

    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(12);

    v.widgets.noninteractive.bg_fill = BG_SURFACE;
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    v.widgets.noninteractive.corner_radius = CornerRadius::same(10);

    v.widgets.inactive.bg_fill = BG_CHIP;
    v.widgets.inactive.weak_bg_fill = BG_CHIP;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::TRANSPARENT);
    v.widgets.inactive.corner_radius = CornerRadius::same(12);

    v.widgets.hovered.bg_fill = Color32::from_rgb(48, 48, 48);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(48, 48, 48);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(72, 72, 72));
    v.widgets.hovered.corner_radius = CornerRadius::same(12);

    v.widgets.active.bg_fill = acc;
    v.widgets.active.weak_bg_fill = acc;
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, acc);
    v.widgets.active.corner_radius = CornerRadius::same(12);

    v.widgets.open.corner_radius = CornerRadius::same(12);

    style.visuals = v;
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    ctx.set_style(style);
}

/// Paint the actual blurred album/playlist cover art itself behind Playlist / Now Playing
/// views (just like `music.youtube.com`), stretched cleanly across the top hero region
/// and already faded seamlessly into `#030303` at the bottom edge (100% CPU, 0 VRAM).
pub fn paint_blurred_cover_backdrop(
    painter: &egui::Painter,
    rect: Rect,
    backdrop: &TextureHandle,
    uv_top: f32,
    uv_bottom: f32,
) {
    painter.image(
        backdrop.id(),
        rect,
        Rect::from_min_max(pos2(0.0, uv_top), pos2(1.0, uv_bottom)),
        Color32::WHITE,
    );
}

/// Draw crisp square album artwork with optional hover play-circle overlay (exact YTM style).
pub fn draw_thumb(
    ui: &mut Ui,
    tex: Option<&TextureHandle>,
    size: Vec2,
    rounding: u8,
    accent: Color32,
    show_hover_play: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter();
    let cr = CornerRadius::same(rounding);

    if let Some(t) = tex {
        // Use RectShape with texture so album artwork & circular avatars get true anti-aliased rounded corners!
        let shape = egui::epaint::RectShape::filled(rect, cr, Color32::WHITE).with_texture(
            t.id(),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        );
        painter.add(shape);
    } else {
        painter.rect_filled(rect, cr, Color32::from_rgb(28, 28, 28));
        let c = rect.center();
        let w = (size.x * 0.075).max(2.5);
        let h1 = size.y * 0.24;
        let h2 = size.y * 0.40;
        let h3 = size.y * 0.20;
        let col = Color32::from_rgb(90, 90, 90);
        painter.rect_filled(
            Rect::from_center_size(pos2(c.x - w * 1.8, c.y + (h2 - h1) * 0.5), Vec2::new(w, h1)),
            CornerRadius::same(1),
            col,
        );
        painter.rect_filled(
            Rect::from_center_size(c, Vec2::new(w, h2)),
            CornerRadius::same(1),
            accent,
        );
        painter.rect_filled(
            Rect::from_center_size(pos2(c.x + w * 1.8, c.y + (h2 - h3) * 0.5), Vec2::new(w, h3)),
            CornerRadius::same(1),
            col,
        );
    }

    if show_hover_play && resp.hovered() {
        painter.rect_filled(rect, cr, Color32::from_rgba_unmultiplied(0, 0, 0, 110));
        let play_r = (size.x * 0.14).clamp(13.0, 22.0);
        let center = if size.x >= 96.0 {
            pos2(rect.right() - play_r - 10.0, rect.bottom() - play_r - 10.0)
        } else {
            rect.center()
        };
        painter.circle_filled(center, play_r, Color32::from_rgba_unmultiplied(0, 0, 0, 195));
        paint_icon(painter, center, play_r * 1.05, Icon::Play, Color32::WHITE);
    }

    resp
}

pub fn badge_pill(ui: &mut Ui, text: &str, color: Color32) {
    let bg = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 36);
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).strong().color(color));
        });
}

pub enum TrackRowAction {
    Play,
    AddToQueue,
    Download,
    DeleteOffline,
}

/// Sleek YouTube Music flat track row (clean, frameless, subtle hover highlight & hover-only actions).
#[allow(clippy::too_many_arguments)]
pub fn render_track_row(
    ui: &mut Ui,
    index: Option<usize>,
    track: &Track,
    is_current: bool,
    is_downloaded: bool,
    dl_status: Option<&DownloadStatus>,
    compact: bool,
    offline_mode: bool,
    show_delete: bool,
    accent: Color32,
    images: &mut ImageCache,
) -> Option<TrackRowAction> {
    let mut action = None;
    let row_h = if compact { 46.0 } else { 58.0 };
    let art_sz = if compact { 36.0 } else { 42.0 };
    let playable = !offline_mode || is_downloaded || track.is_offline_available();

    // Check pointer hover over this row's rect ahead of time so hover-only icons & background feel instant
    let next_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), row_h));
    let row_hovered = ui.rect_contains_pointer(next_rect);

    let row_bg = if is_current {
        Color32::from_rgba_premultiplied(16, 16, 16, 16)
    } else if row_hovered {
        Color32::from_rgba_premultiplied(12, 12, 12, 12)
    } else {
        Color32::TRANSPARENT
    };

    let show_hover_actions = row_hovered || show_delete || dl_status.is_some();

    Frame::new()
        .fill(row_bg)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_min_height(row_h - 12.0);
            ui.horizontal(|ui| {
                if let Some(idx) = index {
                    let (nrect, _) = ui.allocate_exact_size(Vec2::new(26.0, art_sz), Sense::hover());
                    if is_current {
                        paint_icon(ui.painter(), nrect.center(), 12.0, Icon::VolumeHigh, Color32::WHITE);
                    } else {
                        ui.painter().text(
                            nrect.center(),
                            egui::Align2::CENTER_CENTER,
                            format!("{}", idx + 1),
                            egui::FontId::proportional(13.0),
                            TEXT_MUTED,
                        );
                    }
                }

                let tex = images.get_or_load_row(
                    track.local_thumb_path.as_deref(),
                    track.thumbnail_url.as_deref(),
                );
                let art_resp = draw_thumb(
                    ui,
                    tex.as_ref(),
                    Vec2::splat(art_sz),
                    6,
                    accent,
                    playable && !is_current,
                );
                // Active playing track: dark dimmed overlay + crisp white speaker/playing icon on thumbnail (exact YTM!)
                if is_current {
                    let ar = art_resp.rect;
                    ui.painter().rect_filled(
                        ar,
                        CornerRadius::same(6),
                        Color32::from_rgba_unmultiplied(0, 0, 0, 145),
                    );
                    paint_icon(ui.painter(), ar.center(), 16.0, Icon::VolumeHigh, Color32::WHITE);
                }
                if art_resp.clicked() && playable {
                    action = Some(TrackRowAction::Play);
                }

                ui.add_space(10.0);

                // Title & artist column
                let right_reserve = if show_hover_actions { 150.0 } else { 64.0 };
                let avail_w = (ui.available_width() - right_reserve).max(120.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(avail_w, art_sz),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ui.add_space(if compact { 1.0 } else { 3.0 });
                        let title_color = if !playable { TEXT_MUTED } else { TEXT_PRIMARY };
                        let title_resp = ui.add(
                            egui::Label::new(
                                RichText::new(&track.title)
                                    .size(if compact { 13.5 } else { 14.5 })
                                    .strong()
                                    .color(title_color),
                            )
                            .truncate()
                            .sense(Sense::click()),
                        );
                        if title_resp.clicked() && playable {
                            action = Some(TrackRowAction::Play);
                        }

                        let mut sub = track.artist_display();
                        if let Some(ref alb) = track.album {
                            if !alb.is_empty() {
                                sub.push_str("  •  ");
                                sub.push_str(alb);
                            }
                        }
                        let sub_resp = ui.add(
                            egui::Label::new(RichText::new(sub).size(13.0).color(TEXT_SECONDARY))
                                .truncate()
                                .sense(Sense::click()),
                        );
                        if sub_resp.clicked() && playable {
                            action = Some(TrackRowAction::Play);
                        }
                    },
                );
                // Also allow clicking the empty middle space of the row (left of right-side action buttons)
                let body_hit = Rect::from_min_max(
                    pos2(next_rect.left(), next_rect.top()),
                    pos2((next_rect.right() - right_reserve).max(next_rect.left() + 80.0), next_rect.bottom()),
                );
                let body_resp = ui.interact(
                    body_hit,
                    ui.id().with(("track_row_body", &track.video_id)),
                    Sense::click(),
                );
                if body_resp.clicked() && playable {
                    action = Some(TrackRowAction::Play);
                }

                // Right-aligned duration (hidden if absent, e.g. YTM Top search rows) & hover-only vector actions!
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let has_dur = track.duration_secs.is_some()
                        || track
                            .duration_text
                            .as_deref()
                            .map(|s| !s.is_empty())
                            .unwrap_or(false);
                    if has_dur {
                        ui.add_sized(
                            [46.0, art_sz],
                            egui::Label::new(
                                RichText::new(track.duration_display())
                                    .size(13.0)
                                    .color(TEXT_SECONDARY),
                            ),
                        );
                    }

                    if show_delete {
                        if icon_button(
                            ui,
                            Icon::Trash,
                            15.0,
                            28.0,
                            TEXT_SECONDARY,
                            Color32::from_rgb(255, 90, 90),
                            "Remove download",
                        )
                        .clicked()
                        {
                            action = Some(TrackRowAction::DeleteOffline);
                        }
                    } else if let Some(st) = dl_status {
                        match st {
                            DownloadStatus::Queued => {
                                ui.label(RichText::new("Queued").size(11.0).color(AMBER_WARN));
                            }
                            DownloadStatus::Downloading { downloaded, total } => {
                                let label = if let Some(tot) = total {
                                    let pct = ((*downloaded as f64 / (*tot).max(1) as f64) * 100.0) as u32;
                                    format!("{pct}%")
                                } else {
                                    "...".to_string()
                                };
                                ui.label(RichText::new(label).size(11.5).color(accent));
                            }
                            DownloadStatus::Completed => {
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                                paint_icon(ui.painter(), r.center(), 14.0, Icon::Downloads, GREEN_OFFLINE);
                            }
                            DownloadStatus::Failed(err) => {
                                if icon_button(
                                    ui,
                                    Icon::Downloads,
                                    15.0,
                                    28.0,
                                    AMBER_WARN,
                                    Color32::WHITE,
                                    err,
                                )
                                .clicked()
                                {
                                    action = Some(TrackRowAction::Download);
                                }
                            }
                        }
                    } else if is_downloaded && row_hovered {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                        paint_icon(ui.painter(), r.center(), 14.0, Icon::Downloads, GREEN_OFFLINE);
                    } else if !offline_mode && row_hovered {
                        if icon_button(
                            ui,
                            Icon::Downloads,
                            15.0,
                            28.0,
                            TEXT_SECONDARY,
                            Color32::WHITE,
                            "Download",
                        )
                        .clicked()
                        {
                            action = Some(TrackRowAction::Download);
                        }
                    }

                    if playable
                        && row_hovered
                        && icon_button(
                            ui,
                            Icon::QueueAdd,
                            15.0,
                            28.0,
                            TEXT_SECONDARY,
                            Color32::WHITE,
                            "Add to queue",
                        )
                        .clicked()
                    {
                        action = Some(TrackRowAction::AddToQueue);
                    }
                });
            });
        });

    action
}
