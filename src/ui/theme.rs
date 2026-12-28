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
    v.interact_cursor = Some(egui::CursorIcon::PointingHand);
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
    style.interaction.selectable_labels = false;
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    let mut scroll = egui::style::ScrollStyle::solid();
    scroll.bar_width = 8.0;
    scroll.handle_min_length = 40.0;
    scroll.bar_inner_margin = 4.0;
    scroll.bar_outer_margin = 2.0;
    style.spacing.scroll = scroll;
    ctx.set_style(style);

    let scroll_speed = native_windows_wheel_scroll_px();
    ctx.options_mut(|o| {
        o.line_scroll_speed = scroll_speed;
    });
}

fn native_windows_wheel_scroll_px() -> f32 {
    #[cfg(windows)]
    {
        let mut lines: u32 = 3;
        let ok = unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
                windows_sys::Win32::UI::WindowsAndMessaging::SPI_GETWHEELSCROLLLINES,
                0,
                &mut lines as *mut u32 as *mut core::ffi::c_void,
                0,
            )
        };
        if ok != 0 {
            if lines == u32::MAX {
                return 420.0;
            }
            return (lines.clamp(1, 20) as f32) * 38.0;
        }
    }
    114.0
}

/// Automatically switches the OS cursor to `PointingHand` whenever the pointer hovers ANY enabled
/// clickable widget in the app (custom-painted cards, rows, thumbnails, icons, clickable labels),
/// while preserving text I-beam, resize cursors, and Default cursor over empty ScrollArea canvas!
pub fn apply_hover_pointer_cursor(ctx: &Context) {
    let cur_icon = ctx.output(|o| o.cursor_icon);
    if cur_icon == egui::CursorIcon::Default {
        let hovered_ids: Vec<egui::Id> =
            ctx.interaction_snapshot(|snap| snap.hovered.iter().copied().collect());
        let hovering_clickable = hovered_ids.into_iter().any(|id| {
            ctx.read_response(id)
                .map(|r| r.sense.senses_click() && r.enabled())
                .unwrap_or(false)
        });
        if hovering_clickable {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }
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

/// Smooth wave-shimmer gray for YouTube Music-style skeleton loading placeholders.
pub fn skeleton_shimmer_color(ctx: &egui::Context, phase: f32) -> Color32 {
    let t = ctx.input(|i| i.time) as f32;
    let wave = ((t * 4.0 - phase).sin() * 0.5 + 0.5).powf(1.3);
    let v = (24.0 + wave * 20.0).round() as u8;
    Color32::from_rgb(v, v, v)
}

/// Rounded rectangular skeleton block with smooth shimmer animation.
pub fn skeleton_rect(ui: &mut Ui, size: Vec2, rounding: u8, phase: f32) -> Rect {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let col = skeleton_shimmer_color(ui.ctx(), phase);
    ui.painter().rect_filled(rect, CornerRadius::same(rounding), col);
    rect
}

/// Circular skeleton placeholder with smooth shimmer animation.
pub fn skeleton_circle(ui: &mut Ui, diameter: f32, phase: f32) -> Rect {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::hover());
    let col = skeleton_shimmer_color(ui.ctx(), phase);
    ui.painter().circle_filled(rect.center(), diameter * 0.5, col);
    rect
}

/// Skeleton shelves matching YouTube Music Home & Explore carousels.
pub fn render_skeleton_shelves(ui: &mut Ui, shelf_count: usize) {
    let avail_w = ui.available_width();
    let card_w = 166.0_f32;
    let cols = ((avail_w + 16.0) / (card_w + 16.0)).floor().max(2.0).min(8.0) as usize;
    for s in 0..shelf_count {
        let base_phase = s as f32 * 0.45;
        let title_w = if s % 2 == 0 { 196.0 } else { 154.0 };
        skeleton_rect(ui, Vec2::new(title_w, 22.0), 6, base_phase);
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            for c in 0..cols {
                let p = base_phase + c as f32 * 0.16;
                ui.vertical(|ui| {
                    ui.set_width(card_w);
                    skeleton_rect(ui, Vec2::splat(card_w), 12, p);
                    ui.add_space(8.0);
                    let w1 = 110.0 + ((c * 29 + s * 17) % 44) as f32;
                    let w2 = 76.0 + ((c * 19 + s * 11) % 36) as f32;
                    skeleton_rect(ui, Vec2::new(w1, 13.0), 5, p + 0.08);
                    ui.add_space(6.0);
                    skeleton_rect(ui, Vec2::new(w2, 11.0), 5, p + 0.14);
                });
            }
        });
        ui.add_space(28.0);
    }
}

/// Skeleton track list rows matching YouTube Music Songs / Playlist / Search rows.
pub fn render_skeleton_track_rows(ui: &mut Ui, count: usize, compact: bool) {
    let art_sz = if compact { 36.0 } else { 42.0 };
    for i in 0..count {
        let p = i as f32 * 0.14;
        Frame::new()
            .fill(Color32::TRANSPARENT)
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    skeleton_rect(ui, Vec2::splat(art_sz), 8, p);
                    ui.add_space(8.0);
                    let w1 = 140.0 + ((i * 53) % 130) as f32;
                    let w2 = 95.0 + ((i * 37) % 90) as f32;
                    ui.vertical(|ui| {
                        ui.add_space(3.0);
                        skeleton_rect(ui, Vec2::new(w1, 13.0), 5, p + 0.06);
                        ui.add_space(7.0);
                        skeleton_rect(ui, Vec2::new(w2, 11.0), 5, p + 0.12);
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        skeleton_rect(ui, Vec2::new(34.0, 11.0), 5, p + 0.18);
                    });
                });
            });
    }
}

/// Skeleton wrapped grid matching Library Playlists.
pub fn render_skeleton_card_grid(ui: &mut Ui, count: usize) {
    let card_w = 160.0_f32;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(16.0, 20.0);
        for i in 0..count {
            let p = i as f32 * 0.12;
            ui.vertical(|ui| {
                ui.set_width(card_w);
                skeleton_rect(ui, Vec2::splat(card_w), 12, p);
                ui.add_space(8.0);
                let w1 = 96.0 + ((i * 31) % 48) as f32;
                let w2 = 70.0 + ((i * 19) % 34) as f32;
                skeleton_rect(ui, Vec2::new(w1, 13.0), 5, p + 0.06);
                ui.add_space(6.0);
                skeleton_rect(ui, Vec2::new(w2, 11.0), 5, p + 0.12);
            });
        }
    });
}

/// Skeleton two-column layout matching desktop YouTube Music Playlist/Album view.
pub fn render_skeleton_playlist_view(ui: &mut Ui, compact: bool) {
    let avail_w = ui.available_width();
    let left_col_w = (avail_w * 0.33).clamp(280.0, 380.0);
    let art_sz = (left_col_w - 64.0).clamp(210.0, 268.0);

    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(left_col_w, ui.available_height()),
            egui::Layout::top_down(egui::Align::Center),
            |ui| {
                ui.add_space(28.0);
                skeleton_rect(ui, Vec2::splat(art_sz), 14, 0.0);
                ui.add_space(20.0);
                skeleton_rect(ui, Vec2::new(168.0, 24.0), 7, 0.12);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.add_space(((left_col_w - 114.0) * 0.5).max(0.0));
                    skeleton_circle(ui, 20.0, 0.20);
                    ui.add_space(6.0);
                    skeleton_rect(ui, Vec2::new(82.0, 13.0), 5, 0.24);
                });
                ui.add_space(10.0);
                skeleton_rect(ui, Vec2::new(146.0, 12.0), 5, 0.28);
                ui.add_space(6.0);
                skeleton_rect(ui, Vec2::new(112.0, 12.0), 5, 0.32);
                ui.add_space(24.0);

                // Exact 5 circular action button skeletons (44, 44, 60, 44, 44)
                let total_btn_w = 44.0 + 12.0 + 44.0 + 14.0 + 60.0 + 14.0 + 44.0 + 12.0 + 44.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(left_col_w.max(total_btn_w), 60.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(((left_col_w - total_btn_w) * 0.5).max(0.0));
                        skeleton_circle(ui, 44.0, 0.36);
                        ui.add_space(12.0);
                        skeleton_circle(ui, 44.0, 0.42);
                        ui.add_space(14.0);
                        skeleton_circle(ui, 60.0, 0.48);
                        ui.add_space(14.0);
                        skeleton_circle(ui, 44.0, 0.54);
                        ui.add_space(12.0);
                        skeleton_circle(ui, 44.0, 0.60);
                    },
                );
            },
        );

        ui.add_space(28.0);
        ui.vertical(|ui| {
            ui.add_space(14.0);
            skeleton_rect(ui, Vec2::new(66.0, 16.0), 5, 0.16);
            ui.add_space(12.0);
            render_skeleton_track_rows(ui, 10, compact);
        });
    });
}

/// Skeleton layout matching YouTube Music Search results (Top result card + Songs rows).
pub fn render_skeleton_search_view(ui: &mut Ui, compact: bool) {
    skeleton_rect(ui, Vec2::new(104.0, 18.0), 5, 0.0);
    ui.add_space(10.0);
    let card_w = ui.available_width().min(720.0);
    Frame::new()
        .fill(Color32::from_rgb(18, 18, 18))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new((card_w - 32.0).max(200.0), 64.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    skeleton_rect(ui, Vec2::splat(64.0), 8, 0.08);
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.add_space(10.0);
                        skeleton_rect(ui, Vec2::new(180.0, 16.0), 5, 0.14);
                        ui.add_space(8.0);
                        skeleton_rect(ui, Vec2::new(130.0, 12.0), 5, 0.20);
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        skeleton_rect(ui, Vec2::new(82.0, 32.0), 16, 0.28);
                        ui.add_space(8.0);
                        skeleton_rect(ui, Vec2::new(72.0, 32.0), 16, 0.24);
                    });
                },
            );
        });

    ui.add_space(22.0);
    skeleton_rect(ui, Vec2::new(72.0, 18.0), 5, 0.26);
    ui.add_space(8.0);
    render_skeleton_track_rows(ui, 7, compact);
}

/// Skeleton lyrics lines matching YouTube Music LYRICS tab while fetching.
pub fn render_skeleton_lyrics(ui: &mut Ui) {
    let widths = [
        240.0_f32, 310.0, 270.0, 200.0, // stanza 1
        0.0,
        290.0, 230.0, 330.0, 190.0, // stanza 2
        0.0,
        260.0, 300.0, 215.0, // stanza 3
        0.0,
        130.0, // source footer
    ];
    let avail = ui.available_width().max(180.0);
    for (i, w) in widths.into_iter().enumerate() {
        if w <= 0.0 {
            ui.add_space(18.0);
        } else {
            let p = i as f32 * 0.14;
            skeleton_rect(ui, Vec2::new(w.min(avail - 16.0), 15.0), 6, p);
            ui.add_space(10.0);
        }
    }
}

/// Draw crisp square album artwork with optional hover play-circle overlay (shimmer skeleton while loading).
pub fn draw_thumb(
    ui: &mut Ui,
    tex: Option<&TextureHandle>,
    size: Vec2,
    rounding: u8,
    _accent: Color32,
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
        let phase = (rect.left() + rect.top()) * 0.003;
        let col = skeleton_shimmer_color(ui.ctx(), phase);
        painter.rect_filled(rect, cr, col);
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
    #[allow(dead_code)]
    AddToQueue,
    Download,
    DeleteOffline,
    Like,
    Dislike,
    OpenMenu(egui::Pos2),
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
                let right_reserve = if show_hover_actions { 206.0 } else { 64.0 };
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
                    ui.id().with(("track_row_body", index, &track.video_id)),
                    Sense::click(),
                );
                if body_resp.clicked() && playable {
                    action = Some(TrackRowAction::Play);
                }

                // Right-aligned duration & desktop YTM hover actions (`⋮`, Like, Dislike, Download/Queue)!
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

                    if row_hovered {
                        let more_resp = icon_button(
                            ui,
                            Icon::MoreVert,
                            15.0,
                            28.0,
                            TEXT_SECONDARY,
                            Color32::WHITE,
                            "Action menu",
                        );
                        if more_resp.clicked() {
                            action = Some(TrackRowAction::OpenMenu(more_resp.rect.left_bottom()));
                        }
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

                    if !offline_mode && row_hovered {
                        let liked = track.is_liked.unwrap_or(false);
                        let disliked = track.is_disliked.unwrap_or(false);
                        if icon_button(
                            ui,
                            if liked { Icon::ThumbUpFilled } else { Icon::ThumbUp },
                            14.0,
                            28.0,
                            if liked { Color32::WHITE } else { TEXT_SECONDARY },
                            Color32::WHITE,
                            if liked { "Remove like" } else { "Like" },
                        )
                        .clicked()
                        {
                            action = Some(TrackRowAction::Like);
                        }
                        if icon_button(
                            ui,
                            if disliked { Icon::ThumbDownFilled } else { Icon::ThumbDown },
                            14.0,
                            28.0,
                            if disliked { Color32::WHITE } else { TEXT_SECONDARY },
                            Color32::WHITE,
                            if disliked { "Remove dislike" } else { "Dislike" },
                        )
                        .clicked()
                        {
                            action = Some(TrackRowAction::Dislike);
                        }
                    }
                });
            });
        });

    action
}

#[cfg(test)]
mod cursor_tests {
    use super::*;

    #[test]
    fn pointer_cursor_activates_for_all_clickable_widgets_and_preserves_text_and_default() {
        let ctx = Context::default();
        configure_egui(&ctx, AccentTheme::YouTubeRed);

        let mut text = String::from("hello");
        let run_at = |pt: egui::Pos2, t: f64, txt: &mut String| -> egui::CursorIcon {
            let mut raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(600.0, 400.0),
                )),
                time: Some(t),
                ..Default::default()
            };
            raw.events.push(egui::Event::PointerMoved(pt));
            let out = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        let _ = ui.allocate_exact_size(egui::vec2(160.0, 90.0), Sense::click());
                        let _ = ui.add(egui::Label::new("Clickable Track").sense(Sense::click()));
                        let _ = ui.add(egui::TextEdit::singleline(txt).desired_width(180.0));
                        ui.allocate_space(egui::vec2(500.0, 200.0));
                    });
                });
                apply_hover_pointer_cursor(ctx);
            });
            out.platform_output.cursor_icon
        };

        let _ = run_at(egui::pos2(50.0, 40.0), 1.0, &mut text);
        assert_eq!(
            run_at(egui::pos2(50.0, 40.0), 2.0, &mut text),
            egui::CursorIcon::PointingHand,
            "Hovering clickable region inside ScrollArea MUST show PointingHand"
        );

        let _ = run_at(egui::pos2(40.0, 112.0), 3.0, &mut text);
        assert_eq!(
            run_at(egui::pos2(40.0, 112.0), 4.0, &mut text),
            egui::CursorIcon::PointingHand,
            "Hovering clickable label MUST show PointingHand"
        );

        let _ = run_at(egui::pos2(50.0, 140.0), 5.0, &mut text);
        assert_eq!(
            run_at(egui::pos2(50.0, 140.0), 6.0, &mut text),
            egui::CursorIcon::Text,
            "Hovering TextEdit MUST preserve I-beam Text cursor"
        );

        let _ = run_at(egui::pos2(500.0, 350.0), 7.0, &mut text);
        assert_eq!(
            run_at(egui::pos2(500.0, 350.0), 8.0, &mut text),
            egui::CursorIcon::Default,
            "Hovering empty ScrollArea canvas MUST stay Default cursor"
        );
    }
}
