use egui::{
    pos2, vec2, Color32, ColorImage, CornerRadius, Painter, Pos2, Rect, Response, Sense, Stroke,
    TextureHandle, TextureOptions, Ui, Vec2,
};

pub const OFFICIAL_YTM_LOGO_PNG: &[u8] = include_bytes!("../../assets/ytm_logo_144.png");

/// Crisp custom vector icons drawn via `egui::Painter` (0 RAM overhead, 0 VRAM, identical to YTM web).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Menu,
    Home,
    Explore,
    Library,
    Downloads,
    Search,
    Settings,
    Play,
    Pause,
    Prev,
    Next,
    Shuffle,
    Repeat,
    RepeatOne,
    VolumeHigh,
    VolumeLow,
    VolumeMute,
    ThumbUp,
    ThumbUpFilled,
    ThumbDown,
    ThumbDownFilled,
    Album,
    Artist,
    Account,
    QueueAdd,
    ChevronUp,
    ChevronDown,
    Close,
    Trash,
    Offline,
    Refresh,
    Folder,
    Edit,
    Share,
    MoreVert,
    Radio,
    PlayNext,
    PlaylistAdd,
    Pin,
    Globe,
    Link,
    Lock,
    Vote,
    Copy,
    PersonAdd,
    NewReleases,
    Charts,
    Moods,
    History,
    Fullscreen,
    FullscreenExit,
}

/// Draw the official YouTube Music logo (`assets/ytm_logo_144.png`) cached as a tiny CPU texture.
pub fn draw_ytm_logo(ui: &mut Ui, diameter: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::click());
    let tex_id = egui::Id::new("official_ytm_logo_tex");
    let handle: Option<TextureHandle> = ui
        .ctx()
        .data_mut(|d| d.get_temp::<TextureHandle>(tex_id))
        .or_else(|| {
            let img = image::load_from_memory(OFFICIAL_YTM_LOGO_PNG).ok()?;
            let rgba = img
                .resize_exact(72, 72, image::imageops::FilterType::Lanczos3)
                .to_rgba8();
            let cimg = ColorImage::from_rgba_unmultiplied([72, 72], rgba.as_raw());
            let h = ui
                .ctx()
                .load_texture("official_ytm_logo", cimg, TextureOptions::LINEAR);
            ui.ctx().data_mut(|d| d.insert_temp(tex_id, h.clone()));
            Some(h)
        });

    if let Some(tex) = handle {
        ui.painter().image(
            tex.id(),
            rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    resp
}

/// Interactive circular/pill icon button with smooth YTM-style hover circle.
pub fn icon_button(
    ui: &mut Ui,
    icon: Icon,
    icon_size: f32,
    hit_size: f32,
    color: Color32,
    hover_color: Color32,
    tooltip: &str,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(hit_size), Sense::click());
    if resp.hovered() {
        ui.painter().circle_filled(
            rect.center(),
            hit_size * 0.48,
            Color32::from_rgba_premultiplied(24, 24, 24, 24),
        );
    }
    let col = if resp.hovered() { hover_color } else { color };
    paint_icon(ui.painter(), rect.center(), icon_size, icon, col);
    if !tooltip.is_empty() {
        resp.on_hover_text(tooltip)
    } else {
        resp
    }
}

pub fn paint_icon(p: &Painter, c: Pos2, size: f32, icon: Icon, color: Color32) {
    let s = size * 0.5;
    let sw = (size * 0.095).clamp(1.3, 2.2);
    let st = Stroke::new(sw, color);

    match icon {
        Icon::Menu => {
            for dy in [-s * 0.52, 0.0, s * 0.52] {
                p.line_segment([pos2(c.x - s * 0.72, c.y + dy), pos2(c.x + s * 0.72, c.y + dy)], st);
            }
        }
        Icon::Home => {
            // Roof
            p.line_segment([pos2(c.x - s * 0.78, c.y - s * 0.05), pos2(c.x, c.y - s * 0.78)], st);
            p.line_segment([pos2(c.x, c.y - s * 0.78), pos2(c.x + s * 0.78, c.y - s * 0.05)], st);
            // Walls + base
            p.line_segment([pos2(c.x - s * 0.56, c.y - s * 0.22), pos2(c.x - s * 0.56, c.y + s * 0.74)], st);
            p.line_segment([pos2(c.x + s * 0.56, c.y - s * 0.22), pos2(c.x + s * 0.56, c.y + s * 0.74)], st);
            p.line_segment([pos2(c.x - s * 0.56, c.y + s * 0.74), pos2(c.x + s * 0.56, c.y + s * 0.74)], st);
            // Door
            p.rect_stroke(
                Rect::from_min_max(pos2(c.x - s * 0.2, c.y + s * 0.18), pos2(c.x + s * 0.2, c.y + s * 0.74)),
                CornerRadius::ZERO,
                st,
                egui::StrokeKind::Middle,
            );
        }
        Icon::Explore => {
            p.circle_stroke(c, s * 0.76, st);
            // Compass needle diamond
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x + s * 0.38, c.y - s * 0.38),
                    pos2(c.x + s * 0.12, c.y + s * 0.12),
                    pos2(c.x - s * 0.38, c.y + s * 0.38),
                    pos2(c.x - s * 0.12, c.y - s * 0.12),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Library => {
            // Music note inside stacked library frame
            let box_r = Rect::from_min_max(pos2(c.x - s * 0.42, c.y - s * 0.72), pos2(c.x + s * 0.76, c.y + s * 0.46));
            p.rect_stroke(box_r, CornerRadius::same(2), st, egui::StrokeKind::Middle);
            // Outer L-stack lines
            p.line_segment([pos2(c.x - s * 0.74, c.y - s * 0.36), pos2(c.x - s * 0.74, c.y + s * 0.74)], st);
            p.line_segment([pos2(c.x - s * 0.74, c.y + s * 0.74), pos2(c.x + s * 0.42, c.y + s * 0.74)], st);
            // Note inside
            p.circle_filled(pos2(c.x + s * 0.08, c.y + s * 0.16), s * 0.16, color);
            p.line_segment([pos2(c.x + s * 0.22, c.y + s * 0.14), pos2(c.x + s * 0.22, c.y - s * 0.42)], st);
            p.line_segment([pos2(c.x + s * 0.22, c.y - s * 0.42), pos2(c.x + s * 0.48, c.y - s * 0.32)], st);
        }
        Icon::Downloads => {
            p.line_segment([pos2(c.x, c.y - s * 0.72), pos2(c.x, c.y + s * 0.30)], st);
            p.line_segment([pos2(c.x - s * 0.38, c.y - s * 0.04), pos2(c.x, c.y + s * 0.34)], st);
            p.line_segment([pos2(c.x + s * 0.38, c.y - s * 0.04), pos2(c.x, c.y + s * 0.34)], st);
            p.line_segment([pos2(c.x - s * 0.62, c.y + s * 0.68), pos2(c.x + s * 0.62, c.y + s * 0.68)], st);
        }
        Icon::Search => {
            let gc = pos2(c.x - s * 0.16, c.y - s * 0.16);
            p.circle_stroke(gc, s * 0.54, st);
            p.line_segment(
                [pos2(gc.x + s * 0.38, gc.y + s * 0.38), pos2(c.x + s * 0.76, c.y + s * 0.76)],
                Stroke::new(sw * 1.15, color),
            );
        }
        Icon::Settings => {
            p.circle_stroke(c, s * 0.32, st);
            p.circle_stroke(c, s * 0.64, Stroke::new(sw * 0.9, color));
            for i in 0..6 {
                let a = (i as f32) * std::f32::consts::PI / 3.0;
                let (sin, cos) = a.sin_cos();
                p.line_segment(
                    [pos2(c.x + cos * s * 0.62, c.y + sin * s * 0.62), pos2(c.x + cos * s * 0.88, c.y + sin * s * 0.88)],
                    Stroke::new(sw * 1.2, color),
                );
            }
        }
        Icon::Play => {
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x - s * 0.48, c.y - s * 0.72),
                    pos2(c.x + s * 0.74, c.y),
                    pos2(c.x - s * 0.48, c.y + s * 0.72),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Pause => {
            let bw = (s * 0.34).max(2.5);
            let bh = s * 1.38;
            p.rect_filled(
                Rect::from_center_size(pos2(c.x - s * 0.34, c.y), vec2(bw, bh)),
                CornerRadius::same(1),
                color,
            );
            p.rect_filled(
                Rect::from_center_size(pos2(c.x + s * 0.34, c.y), vec2(bw, bh)),
                CornerRadius::same(1),
                color,
            );
        }
        Icon::Next => {
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x - s * 0.62, c.y - s * 0.62),
                    pos2(c.x + s * 0.30, c.y),
                    pos2(c.x - s * 0.62, c.y + s * 0.62),
                ],
                color,
                Stroke::NONE,
            ));
            p.rect_filled(
                Rect::from_center_size(pos2(c.x + s * 0.54, c.y), vec2((s * 0.26).max(2.0), s * 1.24)),
                CornerRadius::same(1),
                color,
            );
        }
        Icon::Prev => {
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x + s * 0.62, c.y - s * 0.62),
                    pos2(c.x - s * 0.30, c.y),
                    pos2(c.x + s * 0.62, c.y + s * 0.62),
                ],
                color,
                Stroke::NONE,
            ));
            p.rect_filled(
                Rect::from_center_size(pos2(c.x - s * 0.54, c.y), vec2((s * 0.26).max(2.0), s * 1.24)),
                CornerRadius::same(1),
                color,
            );
        }
        Icon::Shuffle => {
            // Crossing paths + arrowheads
            p.line_segment([pos2(c.x - s * 0.72, c.y - s * 0.44), pos2(c.x - s * 0.22, c.y - s * 0.44)], st);
            p.line_segment([pos2(c.x - s * 0.22, c.y - s * 0.44), pos2(c.x + s * 0.22, c.y + s * 0.44)], st);
            p.line_segment([pos2(c.x + s * 0.22, c.y + s * 0.44), pos2(c.x + s * 0.72, c.y + s * 0.44)], st);

            p.line_segment([pos2(c.x - s * 0.72, c.y + s * 0.44), pos2(c.x - s * 0.22, c.y + s * 0.44)], st);
            p.line_segment([pos2(c.x - s * 0.22, c.y + s * 0.44), pos2(c.x + s * 0.22, c.y - s * 0.44)], st);
            p.line_segment([pos2(c.x + s * 0.22, c.y - s * 0.44), pos2(c.x + s * 0.72, c.y - s * 0.44)], st);

            // Tiny arrowheads
            p.line_segment([pos2(c.x + s * 0.50, c.y - s * 0.66), pos2(c.x + s * 0.74, c.y - s * 0.44)], st);
            p.line_segment([pos2(c.x + s * 0.50, c.y - s * 0.22), pos2(c.x + s * 0.74, c.y - s * 0.44)], st);
            p.line_segment([pos2(c.x + s * 0.50, c.y + s * 0.22), pos2(c.x + s * 0.74, c.y + s * 0.44)], st);
            p.line_segment([pos2(c.x + s * 0.50, c.y + s * 0.66), pos2(c.x + s * 0.74, c.y + s * 0.44)], st);
        }
        Icon::Repeat | Icon::RepeatOne => {
            // Top bar -> right arrow
            p.line_segment([pos2(c.x - s * 0.56, c.y - s * 0.42), pos2(c.x + s * 0.58, c.y - s * 0.42)], st);
            p.line_segment([pos2(c.x - s * 0.56, c.y - s * 0.42), pos2(c.x - s * 0.56, c.y + s * 0.02)], st);
            p.line_segment([pos2(c.x + s * 0.36, c.y - s * 0.66), pos2(c.x + s * 0.62, c.y - s * 0.42)], st);
            p.line_segment([pos2(c.x + s * 0.36, c.y - s * 0.18), pos2(c.x + s * 0.62, c.y - s * 0.42)], st);
            // Bottom bar -> left arrow
            p.line_segment([pos2(c.x + s * 0.56, c.y + s * 0.42), pos2(c.x - s * 0.58, c.y + s * 0.42)], st);
            p.line_segment([pos2(c.x + s * 0.56, c.y + s * 0.42), pos2(c.x + s * 0.56, c.y - s * 0.02)], st);
            p.line_segment([pos2(c.x - s * 0.36, c.y + s * 0.18), pos2(c.x - s * 0.62, c.y + s * 0.42)], st);
            p.line_segment([pos2(c.x - s * 0.36, c.y + s * 0.66), pos2(c.x - s * 0.62, c.y + s * 0.42)], st);
            if icon == Icon::RepeatOne {
                p.circle_filled(c, s * 0.18, color);
            }
        }
        Icon::VolumeHigh | Icon::VolumeLow | Icon::VolumeMute => {
            // Speaker cone
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x - s * 0.72, c.y - s * 0.26),
                    pos2(c.x - s * 0.30, c.y - s * 0.26),
                    pos2(c.x + s * 0.10, c.y - s * 0.62),
                    pos2(c.x + s * 0.10, c.y + s * 0.62),
                    pos2(c.x - s * 0.30, c.y + s * 0.26),
                    pos2(c.x - s * 0.72, c.y + s * 0.26),
                ],
                color,
                Stroke::NONE,
            ));
            if icon == Icon::VolumeMute {
                p.line_segment([pos2(c.x + s * 0.32, c.y - s * 0.30), pos2(c.x + s * 0.80, c.y + s * 0.30)], st);
                p.line_segment([pos2(c.x + s * 0.80, c.y - s * 0.30), pos2(c.x + s * 0.32, c.y + s * 0.30)], st);
            } else {
                p.line_segment([pos2(c.x + s * 0.36, c.y - s * 0.28), pos2(c.x + s * 0.46, c.y)], st);
                p.line_segment([pos2(c.x + s * 0.46, c.y), pos2(c.x + s * 0.36, c.y + s * 0.28)], st);
                if icon == Icon::VolumeHigh {
                    p.line_segment([pos2(c.x + s * 0.62, c.y - s * 0.50), pos2(c.x + s * 0.78, c.y)], st);
                    p.line_segment([pos2(c.x + s * 0.78, c.y), pos2(c.x + s * 0.62, c.y + s * 0.50)], st);
                }
            }
        }
        Icon::ThumbUp | Icon::ThumbUpFilled => {
            // Minimal thumbs-up silhouette
            let cuff = Rect::from_min_max(pos2(c.x - s * 0.74, c.y - s * 0.08), pos2(c.x - s * 0.38, c.y + s * 0.68));
            let hand = vec![
                pos2(c.x - s * 0.28, c.y - s * 0.06),
                pos2(c.x - s * 0.02, c.y - s * 0.74),
                pos2(c.x + s * 0.20, c.y - s * 0.68),
                pos2(c.x + s * 0.14, c.y - s * 0.16),
                pos2(c.x + s * 0.74, c.y - s * 0.16),
                pos2(c.x + s * 0.60, c.y + s * 0.68),
                pos2(c.x - s * 0.28, c.y + s * 0.68),
            ];
            if icon == Icon::ThumbUpFilled {
                p.rect_filled(cuff, CornerRadius::same(1), color);
                p.add(egui::Shape::convex_polygon(hand, color, Stroke::NONE));
            } else {
                p.rect_stroke(cuff, CornerRadius::same(1), st, egui::StrokeKind::Middle);
                p.add(egui::Shape::closed_line(hand, st));
            }
        }
        Icon::QueueAdd => {
            p.line_segment([pos2(c.x - s * 0.72, c.y - s * 0.44), pos2(c.x + s * 0.34, c.y - s * 0.44)], st);
            p.line_segment([pos2(c.x - s * 0.72, c.y), pos2(c.x + s * 0.34, c.y)], st);
            p.line_segment([pos2(c.x - s * 0.72, c.y + s * 0.44), pos2(c.x + s * 0.04, c.y + s * 0.44)], st);
            p.line_segment([pos2(c.x + s * 0.48, c.y + s * 0.10), pos2(c.x + s * 0.48, c.y + s * 0.74)], st);
            p.line_segment([pos2(c.x + s * 0.16, c.y + s * 0.42), pos2(c.x + s * 0.80, c.y + s * 0.42)], st);
        }
        Icon::ChevronUp => {
            p.line_segment([pos2(c.x - s * 0.56, c.y + s * 0.26), pos2(c.x, c.y - s * 0.32)], st);
            p.line_segment([pos2(c.x, c.y - s * 0.32), pos2(c.x + s * 0.56, c.y + s * 0.26)], st);
        }
        Icon::ChevronDown => {
            p.line_segment([pos2(c.x - s * 0.56, c.y - s * 0.26), pos2(c.x, c.y + s * 0.32)], st);
            p.line_segment([pos2(c.x, c.y + s * 0.32), pos2(c.x + s * 0.56, c.y - s * 0.26)], st);
        }
        Icon::Close => {
            p.line_segment([pos2(c.x - s * 0.52, c.y - s * 0.52), pos2(c.x + s * 0.52, c.y + s * 0.52)], st);
            p.line_segment([pos2(c.x + s * 0.52, c.y - s * 0.52), pos2(c.x - s * 0.52, c.y + s * 0.52)], st);
        }
        Icon::Trash => {
            p.line_segment([pos2(c.x - s * 0.62, c.y - s * 0.44), pos2(c.x + s * 0.62, c.y - s * 0.44)], st);
            p.line_segment([pos2(c.x - s * 0.26, c.y - s * 0.68), pos2(c.x + s * 0.26, c.y - s * 0.68)], st);
            p.rect_stroke(
                Rect::from_min_max(pos2(c.x - s * 0.48, c.y - s * 0.44), pos2(c.x + s * 0.48, c.y + s * 0.68)),
                CornerRadius::same(1),
                st,
                egui::StrokeKind::Middle,
            );
        }
        Icon::Offline => {
            p.circle_stroke(c, s * 0.72, st);
            p.line_segment([pos2(c.x - s * 0.48, c.y - s * 0.48), pos2(c.x + s * 0.48, c.y + s * 0.48)], st);
        }
        Icon::Refresh => {
            p.circle_stroke(c, s * 0.60, st);
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x + s * 0.36, c.y - s * 0.74),
                    pos2(c.x + s * 0.74, c.y - s * 0.28),
                    pos2(c.x + s * 0.24, c.y - s * 0.26),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Folder => {
            p.rect_stroke(
                Rect::from_min_max(pos2(c.x - s * 0.72, c.y - s * 0.34), pos2(c.x + s * 0.72, c.y + s * 0.62)),
                CornerRadius::same(2),
                st,
                egui::StrokeKind::Middle,
            );
            p.line_segment([pos2(c.x - s * 0.72, c.y - s * 0.34), pos2(c.x - s * 0.46, c.y - s * 0.60)], st);
            p.line_segment([pos2(c.x - s * 0.46, c.y - s * 0.60), pos2(c.x - s * 0.04, c.y - s * 0.60)], st);
            p.line_segment([pos2(c.x - s * 0.04, c.y - s * 0.60), pos2(c.x + s * 0.12, c.y - s * 0.34)], st);
        }
        Icon::Edit => {
            // Slanted pencil icon matching desktop YTM
            p.line_segment([pos2(c.x - s * 0.66, c.y + s * 0.66), pos2(c.x - s * 0.52, c.y + s * 0.22)], st);
            p.line_segment([pos2(c.x - s * 0.52, c.y + s * 0.22), pos2(c.x + s * 0.36, c.y - s * 0.66)], st);
            p.line_segment([pos2(c.x + s * 0.36, c.y - s * 0.66), pos2(c.x + s * 0.68, c.y - s * 0.34)], st);
            p.line_segment([pos2(c.x + s * 0.68, c.y - s * 0.34), pos2(c.x - s * 0.20, c.y + s * 0.54)], st);
            p.line_segment([pos2(c.x - s * 0.20, c.y + s * 0.54), pos2(c.x - s * 0.66, c.y + s * 0.66)], st);
            p.line_segment([pos2(c.x + s * 0.14, c.y - s * 0.44), pos2(c.x + s * 0.46, c.y - s * 0.12)], st);
        }
        Icon::Share => {
            // Curved forward share arrow matching desktop YTM
            p.line_segment([pos2(c.x + s * 0.08, c.y - s * 0.68), pos2(c.x + s * 0.78, c.y - s * 0.04)], st);
            p.line_segment([pos2(c.x + s * 0.78, c.y - s * 0.04), pos2(c.x + s * 0.08, c.y + s * 0.56)], st);
            p.line_segment([pos2(c.x + s * 0.08, c.y - s * 0.68), pos2(c.x + s * 0.08, c.y - s * 0.28)], st);
            p.line_segment([pos2(c.x + s * 0.08, c.y + s * 0.56), pos2(c.x + s * 0.08, c.y + s * 0.20)], st);
            p.line_segment([pos2(c.x + s * 0.08, c.y - s * 0.28), pos2(c.x - s * 0.44, c.y - s * 0.14)], st);
            p.line_segment([pos2(c.x - s * 0.44, c.y - s * 0.14), pos2(c.x - s * 0.74, c.y + s * 0.56)], st);
            p.line_segment([pos2(c.x - s * 0.74, c.y + s * 0.56), pos2(c.x - s * 0.34, c.y + s * 0.22)], st);
            p.line_segment([pos2(c.x - s * 0.34, c.y + s * 0.22), pos2(c.x + s * 0.08, c.y + s * 0.20)], st);
        }
        Icon::MoreVert => {
            let dr = (size * 0.105).clamp(1.5, 2.4);
            p.circle_filled(pos2(c.x, c.y - s * 0.56), dr, color);
            p.circle_filled(pos2(c.x, c.y), dr, color);
            p.circle_filled(pos2(c.x, c.y + s * 0.56), dr, color);
        }
        Icon::Radio => {
            // Center play triangle + inner/outer radio arcs ("Start mix")
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x - s * 0.16, c.y - s * 0.26),
                    pos2(c.x + s * 0.26, c.y),
                    pos2(c.x - s * 0.16, c.y + s * 0.26),
                ],
                color,
                Stroke::NONE,
            ));
            for (r, dy) in [(s * 0.46, s * 0.34), (s * 0.76, s * 0.56)] {
                p.line_segment([pos2(c.x - r, c.y - dy), pos2(c.x - r - s * 0.10, c.y)], st);
                p.line_segment([pos2(c.x - r - s * 0.10, c.y), pos2(c.x - r, c.y + dy)], st);
                p.line_segment([pos2(c.x + r, c.y - dy), pos2(c.x + r + s * 0.10, c.y)], st);
                p.line_segment([pos2(c.x + r + s * 0.10, c.y), pos2(c.x + r, c.y + dy)], st);
            }
        }
        Icon::PlayNext => {
            // Upward-curving play arrow into top of list ("Play next")
            p.line_segment([pos2(c.x - s * 0.14, c.y - s * 0.44), pos2(c.x + s * 0.74, c.y - s * 0.44)], st);
            p.line_segment([pos2(c.x - s * 0.14, c.y), pos2(c.x + s * 0.74, c.y)], st);
            p.line_segment([pos2(c.x - s * 0.14, c.y + s * 0.44), pos2(c.x + s * 0.74, c.y + s * 0.44)], st);
            p.line_segment([pos2(c.x - s * 0.72, c.y + s * 0.34), pos2(c.x - s * 0.72, c.y - s * 0.44)], st);
            p.line_segment([pos2(c.x - s * 0.72, c.y - s * 0.44), pos2(c.x - s * 0.32, c.y - s * 0.44)], st);
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x - s * 0.42, c.y - s * 0.68),
                    pos2(c.x - s * 0.12, c.y - s * 0.44),
                    pos2(c.x - s * 0.42, c.y - s * 0.20),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::PlaylistAdd => {
            p.line_segment([pos2(c.x - s * 0.74, c.y - s * 0.44), pos2(c.x + s * 0.48, c.y - s * 0.44)], st);
            p.line_segment([pos2(c.x - s * 0.74, c.y), pos2(c.x + s * 0.48, c.y)], st);
            p.line_segment([pos2(c.x - s * 0.74, c.y + s * 0.44), pos2(c.x + s * 0.04, c.y + s * 0.44)], st);
            p.line_segment([pos2(c.x + s * 0.50, c.y + s * 0.12), pos2(c.x + s * 0.50, c.y + s * 0.76)], st);
            p.line_segment([pos2(c.x + s * 0.18, c.y + s * 0.44), pos2(c.x + s * 0.82, c.y + s * 0.44)], st);
        }
        Icon::Pin => {
            // Angled pushpin ("Pin to Listen again")
            p.line_segment([pos2(c.x + s * 0.04, c.y - s * 0.72), pos2(c.x + s * 0.72, c.y - s * 0.04)], st);
            p.line_segment([pos2(c.x + s * 0.18, c.y - s * 0.58), pos2(c.x - s * 0.24, c.y - s * 0.16)], st);
            p.line_segment([pos2(c.x + s * 0.58, c.y - s * 0.18), pos2(c.x + s * 0.16, c.y + s * 0.24)], st);
            p.line_segment([pos2(c.x - s * 0.44, c.y - s * 0.16), pos2(c.x + s * 0.16, c.y + s * 0.44)], st);
            p.line_segment([pos2(c.x - s * 0.14, c.y + s * 0.14), pos2(c.x - s * 0.68, c.y + s * 0.68)], st);
        }
        Icon::Globe => {
            // Globe icon ("Public")
            p.circle_stroke(c, s * 0.76, st);
            p.line_segment([pos2(c.x - s * 0.74, c.y), pos2(c.x + s * 0.74, c.y)], st);
            p.line_segment([pos2(c.x, c.y - s * 0.76), pos2(c.x, c.y + s * 0.76)], st);
            // Meridian arcs (approximated crisply)
            p.line_segment([pos2(c.x - s * 0.34, c.y - s * 0.66), pos2(c.x - s * 0.42, c.y)], st);
            p.line_segment([pos2(c.x - s * 0.42, c.y), pos2(c.x - s * 0.34, c.y + s * 0.66)], st);
            p.line_segment([pos2(c.x + s * 0.34, c.y - s * 0.66), pos2(c.x + s * 0.42, c.y)], st);
            p.line_segment([pos2(c.x + s * 0.42, c.y), pos2(c.x + s * 0.34, c.y + s * 0.66)], st);
        }
        Icon::Link => {
            // Interlocking chain link ("Unlisted")
            let h = s * 0.32;
            p.rect_stroke(
                Rect::from_min_max(pos2(c.x - s * 0.80, c.y - h), pos2(c.x - s * 0.08, c.y + h)),
                CornerRadius::same((h as u8).max(4)),
                st,
                egui::StrokeKind::Middle,
            );
            p.rect_stroke(
                Rect::from_min_max(pos2(c.x + s * 0.08, c.y - h), pos2(c.x + s * 0.80, c.y + h)),
                CornerRadius::same((h as u8).max(4)),
                st,
                egui::StrokeKind::Middle,
            );
            p.line_segment([pos2(c.x - s * 0.28, c.y), pos2(c.x + s * 0.28, c.y)], st);
        }
        Icon::Lock => {
            // Padlock ("Private")
            p.rect_stroke(
                Rect::from_min_max(pos2(c.x - s * 0.56, c.y - s * 0.10), pos2(c.x + s * 0.56, c.y + s * 0.72)),
                CornerRadius::same(2),
                st,
                egui::StrokeKind::Middle,
            );
            // Shackle arch
            p.line_segment([pos2(c.x - s * 0.34, c.y - s * 0.10), pos2(c.x - s * 0.34, c.y - s * 0.44)], st);
            p.line_segment([pos2(c.x + s * 0.34, c.y - s * 0.10), pos2(c.x + s * 0.34, c.y - s * 0.44)], st);
            p.line_segment([pos2(c.x - s * 0.34, c.y - s * 0.44), pos2(c.x - s * 0.18, c.y - s * 0.68)], st);
            p.line_segment([pos2(c.x - s * 0.18, c.y - s * 0.68), pos2(c.x + s * 0.18, c.y - s * 0.68)], st);
            p.line_segment([pos2(c.x + s * 0.18, c.y - s * 0.68), pos2(c.x + s * 0.34, c.y - s * 0.44)], st);
            p.circle_filled(pos2(c.x, c.y + s * 0.30), (size * 0.09).clamp(1.3, 2.2), color);
        }
        Icon::Vote => {
            // Upvote house/arrow outline ("Voting")
            p.line_segment([pos2(c.x, c.y - s * 0.70), pos2(c.x - s * 0.66, c.y + s * 0.02)], st);
            p.line_segment([pos2(c.x, c.y - s * 0.70), pos2(c.x + s * 0.66, c.y + s * 0.02)], st);
            p.line_segment([pos2(c.x - s * 0.66, c.y + s * 0.02), pos2(c.x - s * 0.34, c.y + s * 0.02)], st);
            p.line_segment([pos2(c.x + s * 0.34, c.y + s * 0.02), pos2(c.x + s * 0.66, c.y + s * 0.02)], st);
            p.line_segment([pos2(c.x - s * 0.34, c.y + s * 0.02), pos2(c.x - s * 0.34, c.y + s * 0.66)], st);
            p.line_segment([pos2(c.x + s * 0.34, c.y + s * 0.02), pos2(c.x + s * 0.34, c.y + s * 0.66)], st);
            p.line_segment([pos2(c.x - s * 0.34, c.y + s * 0.66), pos2(c.x + s * 0.34, c.y + s * 0.66)], st);
        }
        Icon::Copy => {
            // Overlapping two-sheet copy icon ("Copy invite link")
            p.rect_stroke(
                Rect::from_min_max(pos2(c.x - s * 0.30, c.y - s * 0.66), pos2(c.x + s * 0.62, c.y + s * 0.34)),
                CornerRadius::same(2),
                st,
                egui::StrokeKind::Middle,
            );
            p.line_segment([pos2(c.x - s * 0.60, c.y - s * 0.28), pos2(c.x - s * 0.60, c.y + s * 0.66)], st);
            p.line_segment([pos2(c.x - s * 0.60, c.y + s * 0.66), pos2(c.x + s * 0.28, c.y + s * 0.66)], st);
        }
        Icon::PersonAdd => {
            // Person silhouette + tiny `+` at bottom-right ("Invite collaborators")
            p.circle_stroke(pos2(c.x - s * 0.16, c.y - s * 0.34), s * 0.34, st);
            // Shoulders arc
            p.line_segment([pos2(c.x - s * 0.72, c.y + s * 0.64), pos2(c.x - s * 0.62, c.y + s * 0.28)], st);
            p.line_segment([pos2(c.x - s * 0.62, c.y + s * 0.28), pos2(c.x - s * 0.16, c.y + s * 0.16)], st);
            p.line_segment([pos2(c.x - s * 0.16, c.y + s * 0.16), pos2(c.x + s * 0.24, c.y + s * 0.28)], st);
            // Small `+`
            p.line_segment([pos2(c.x + s * 0.50, c.y + s * 0.20), pos2(c.x + s * 0.50, c.y + s * 0.72)], st);
            p.line_segment([pos2(c.x + s * 0.24, c.y + s * 0.46), pos2(c.x + s * 0.76, c.y + s * 0.46)], st);
        }
        Icon::NewReleases => {
            // Scalloped starburst badge with music note inside ("New releases")
            p.circle_stroke(c, s * 0.72, st);
            for i in 0..8 {
                let a = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (sin, cos) = a.sin_cos();
                p.line_segment(
                    [pos2(c.x + cos * s * 0.72, c.y + sin * s * 0.72), pos2(c.x + cos * s * 0.88, c.y + sin * s * 0.88)],
                    Stroke::new(sw * 1.1, color),
                );
            }
            p.circle_filled(pos2(c.x - s * 0.12, c.y + s * 0.22), s * 0.15, color);
            p.line_segment([pos2(c.x + s * 0.02, c.y + s * 0.20), pos2(c.x + s * 0.02, c.y - s * 0.34)], st);
            p.line_segment([pos2(c.x + s * 0.02, c.y - s * 0.34), pos2(c.x + s * 0.28, c.y - s * 0.24)], st);
        }
        Icon::Charts => {
            // Upward trending zig-zag chart arrow ("Charts")
            p.line_segment([pos2(c.x - s * 0.74, c.y + s * 0.46), pos2(c.x - s * 0.20, c.y - s * 0.10)], st);
            p.line_segment([pos2(c.x - s * 0.20, c.y - s * 0.10), pos2(c.x + s * 0.12, c.y + s * 0.22)], st);
            p.line_segment([pos2(c.x + s * 0.12, c.y + s * 0.22), pos2(c.x + s * 0.72, c.y - s * 0.42)], st);
            // Arrowhead at top-right
            p.line_segment([pos2(c.x + s * 0.32, c.y - s * 0.42), pos2(c.x + s * 0.72, c.y - s * 0.42)], st);
            p.line_segment([pos2(c.x + s * 0.72, c.y - s * 0.42), pos2(c.x + s * 0.72, c.y - s * 0.02)], st);
        }
        Icon::Moods => {
            // Friendly smiley face ("Moods & genres")
            p.circle_stroke(c, s * 0.76, st);
            let er = (size * 0.09).clamp(1.3, 2.2);
            p.circle_filled(pos2(c.x - s * 0.26, c.y - s * 0.18), er, color);
            p.circle_filled(pos2(c.x + s * 0.26, c.y - s * 0.18), er, color);
            // Smile curve
            p.line_segment([pos2(c.x - s * 0.34, c.y + s * 0.14), pos2(c.x - s * 0.14, c.y + s * 0.34)], st);
            p.line_segment([pos2(c.x - s * 0.14, c.y + s * 0.34), pos2(c.x + s * 0.14, c.y + s * 0.34)], st);
            p.line_segment([pos2(c.x + s * 0.14, c.y + s * 0.34), pos2(c.x + s * 0.34, c.y + s * 0.14)], st);
        }
        Icon::History => {
            // Clock with hands ("History")
            p.circle_stroke(c, s * 0.74, st);
            p.line_segment([c, pos2(c.x, c.y - s * 0.42)], st);
            p.line_segment([c, pos2(c.x + s * 0.34, c.y + s * 0.16)], st);
        }
        Icon::ThumbDown | Icon::ThumbDownFilled => {
            // Exact 180-degree mirror of ThumbUp for symmetrical Like / Dislike icons
            let cuff = Rect::from_min_max(pos2(c.x + s * 0.38, c.y - s * 0.68), pos2(c.x + s * 0.74, c.y + s * 0.08));
            let hand = vec![
                pos2(c.x + s * 0.28, c.y + s * 0.06),
                pos2(c.x + s * 0.02, c.y + s * 0.74),
                pos2(c.x - s * 0.20, c.y + s * 0.68),
                pos2(c.x - s * 0.14, c.y + s * 0.16),
                pos2(c.x - s * 0.74, c.y + s * 0.16),
                pos2(c.x - s * 0.60, c.y - s * 0.68),
                pos2(c.x + s * 0.28, c.y - s * 0.68),
            ];
            if icon == Icon::ThumbDownFilled {
                p.rect_filled(cuff, CornerRadius::same(1), color);
                p.add(egui::Shape::convex_polygon(hand, color, Stroke::NONE));
            } else {
                p.rect_stroke(cuff, CornerRadius::same(1), st, egui::StrokeKind::Middle);
                p.add(egui::Shape::closed_line(hand, st));
            }
        }
        Icon::Album => {
            p.circle_stroke(c, s * 0.76, st);
            p.circle_stroke(c, s * 0.24, st);
        }
        Icon::Artist => {
            p.circle_stroke(pos2(c.x, c.y - s * 0.26), s * 0.32, st);
            p.line_segment([pos2(c.x - s * 0.56, c.y + s * 0.66), pos2(c.x - s * 0.34, c.y + s * 0.26)], st);
            p.line_segment([pos2(c.x - s * 0.34, c.y + s * 0.26), pos2(c.x + s * 0.34, c.y + s * 0.26)], st);
            p.line_segment([pos2(c.x + s * 0.34, c.y + s * 0.26), pos2(c.x + s * 0.56, c.y + s * 0.66)], st);
        }
        Icon::Account => {
            p.circle_stroke(c, s * 0.78, st);
            p.circle_stroke(pos2(c.x, c.y - s * 0.16), s * 0.24, st);
            p.line_segment([pos2(c.x - s * 0.42, c.y + s * 0.52), pos2(c.x - s * 0.22, c.y + s * 0.24)], st);
            p.line_segment([pos2(c.x - s * 0.22, c.y + s * 0.24), pos2(c.x + s * 0.22, c.y + s * 0.24)], st);
            p.line_segment([pos2(c.x + s * 0.22, c.y + s * 0.24), pos2(c.x + s * 0.42, c.y + s * 0.52)], st);
        }
        Icon::Fullscreen => {
            let a = s * 0.72;
            let b = s * 0.28;
            // Top-left corner
            p.line_segment([pos2(c.x - a, c.y - b), pos2(c.x - a, c.y - a)], st);
            p.line_segment([pos2(c.x - a, c.y - a), pos2(c.x - b, c.y - a)], st);
            // Top-right corner
            p.line_segment([pos2(c.x + b, c.y - a), pos2(c.x + a, c.y - a)], st);
            p.line_segment([pos2(c.x + a, c.y - a), pos2(c.x + a, c.y - b)], st);
            // Bottom-left corner
            p.line_segment([pos2(c.x - a, c.y + b), pos2(c.x - a, c.y + a)], st);
            p.line_segment([pos2(c.x - a, c.y + a), pos2(c.x - b, c.y + a)], st);
            // Bottom-right corner
            p.line_segment([pos2(c.x + b, c.y + a), pos2(c.x + a, c.y + a)], st);
            p.line_segment([pos2(c.x + a, c.y + a), pos2(c.x + a, c.y + b)], st);
        }
        Icon::FullscreenExit => {
            let a = s * 0.72;
            let b = s * 0.26;
            // Top-left inward corner
            p.line_segment([pos2(c.x - a, c.y - b), pos2(c.x - b, c.y - b)], st);
            p.line_segment([pos2(c.x - b, c.y - b), pos2(c.x - b, c.y - a)], st);
            // Top-right inward corner
            p.line_segment([pos2(c.x + b, c.y - a), pos2(c.x + b, c.y - b)], st);
            p.line_segment([pos2(c.x + b, c.y - b), pos2(c.x + a, c.y - b)], st);
            // Bottom-left inward corner
            p.line_segment([pos2(c.x - a, c.y + b), pos2(c.x - b, c.y + b)], st);
            p.line_segment([pos2(c.x - b, c.y + b), pos2(c.x - b, c.y + a)], st);
            // Bottom-right inward corner
            p.line_segment([pos2(c.x + b, c.y + a), pos2(c.x + b, c.y + b)], st);
            p.line_segment([pos2(c.x + b, c.y + b), pos2(c.x + a, c.y + b)], st);
        }
    }
}

/// Crisp vector brand emblems inside the 6 desktop YouTube Music Share dialog circles.
pub fn paint_share_brand_icon(p: &Painter, c: Pos2, r: f32, idx: usize) {
    match idx {
        0 => {
            // WhatsApp: white speech bubble outline + phone handset inside
            let st = Stroke::new(2.2_f32, Color32::WHITE);
            p.circle_stroke(c, r * 0.52, st);
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x - r * 0.46, c.y + r * 0.22),
                    pos2(c.x - r * 0.56, c.y + r * 0.54),
                    pos2(c.x - r * 0.22, c.y + r * 0.44),
                ],
                Color32::WHITE,
                Stroke::NONE,
            ));
            // Stylized curved handset
            let hst = Stroke::new(2.6_f32, Color32::WHITE);
            p.line_segment([pos2(c.x - r * 0.22, c.y - r * 0.20), pos2(c.x - r * 0.10, c.y + r * 0.06)], hst);
            p.line_segment([pos2(c.x - r * 0.10, c.y + r * 0.06), pos2(c.x + r * 0.20, c.y + r * 0.22)], hst);
            p.circle_filled(pos2(c.x - r * 0.18, c.y - r * 0.22), 2.4, Color32::WHITE);
            p.circle_filled(pos2(c.x + r * 0.22, c.y + r * 0.18), 2.4, Color32::WHITE);
        }
        1 => {
            // X logo: crisp hollow diagonal ribbon + solid counter-diagonal
            let s = r * 0.48;
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x - s * 0.92, c.y - s),
                    pos2(c.x - s * 0.42, c.y - s),
                    pos2(c.x + s * 0.92, c.y + s),
                    pos2(c.x + s * 0.42, c.y + s),
                ],
                Color32::WHITE,
                Stroke::NONE,
            ));
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x - s * 0.76, c.y - s * 0.86),
                    pos2(c.x - s * 0.52, c.y - s * 0.86),
                    pos2(c.x + s * 0.76, c.y + s * 0.86),
                    pos2(c.x + s * 0.52, c.y + s * 0.86),
                ],
                Color32::from_rgb(10, 10, 10),
                Stroke::NONE,
            ));
            p.line_segment(
                [pos2(c.x + s * 0.74, c.y - s), pos2(c.x - s * 0.78, c.y + s)],
                Stroke::new(2.4_f32, Color32::WHITE),
            );
        }
        2 => {
            // Facebook: bold crisp white lowercase 'f'
            let s = r * 0.54;
            let bar = (r * 0.17).max(3.6);
            // Vertical stem
            p.rect_filled(
                Rect::from_min_max(pos2(c.x - bar * 0.45, c.y - s * 0.62), pos2(c.x + bar * 0.55, c.y + s * 0.98)),
                CornerRadius::ZERO,
                Color32::WHITE,
            );
            // Top curve hook to the right
            p.rect_filled(
                Rect::from_min_max(pos2(c.x - bar * 0.45, c.y - s * 0.96), pos2(c.x + s * 0.52, c.y - s * 0.58)),
                CornerRadius::same(3),
                Color32::WHITE,
            );
            // Horizontal crossbar
            p.rect_filled(
                Rect::from_min_max(pos2(c.x - s * 0.44, c.y - s * 0.16), pos2(c.x + s * 0.46, c.y + s * 0.16)),
                CornerRadius::ZERO,
                Color32::WHITE,
            );
        }
        3 => {
            // Google Messages: overlapping layered blue chat bubbles on white circle
            let blue_back = Color32::from_rgb(66, 133, 244);
            let blue_front = Color32::from_rgb(26, 115, 232);
            p.rect_filled(
                Rect::from_center_size(pos2(c.x + r * 0.08, c.y + r * 0.06), vec2(r * 0.96, r * 0.68)),
                CornerRadius::same(8),
                blue_back,
            );
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x - r * 0.14, c.y + r * 0.36),
                    pos2(c.x + r * 0.14, c.y + r * 0.62),
                    pos2(c.x + r * 0.14, c.y + r * 0.34),
                ],
                blue_back,
                Stroke::NONE,
            ));
            p.rect_filled(
                Rect::from_center_size(pos2(c.x - r * 0.08, c.y - r * 0.08), vec2(r * 0.96, r * 0.66)),
                CornerRadius::same(8),
                blue_front,
            );
        }
        4 => {
            // Email: crisp white solid envelope with gray flap V-cut
            let er = Rect::from_center_size(c, vec2(r * 0.98, r * 0.72));
            p.rect_filled(er, CornerRadius::same(2), Color32::WHITE);
            let flap = Stroke::new(2.0_f32, Color32::from_rgb(136, 136, 136));
            p.line_segment([er.left_top(), pos2(c.x, c.y + r * 0.06)], flap);
            p.line_segment([er.right_top(), pos2(c.x, c.y + r * 0.06)], flap);
        }
        _ => {
            // Reddit: white Snoo head + ears + antenna + orange eyes + smile
            let orange = Color32::from_rgb(255, 69, 0);
            // Ears
            p.circle_filled(pos2(c.x - r * 0.44, c.y + r * 0.04), r * 0.14, Color32::WHITE);
            p.circle_filled(pos2(c.x + r * 0.44, c.y + r * 0.04), r * 0.14, Color32::WHITE);
            // Head oval
            p.rect_filled(
                Rect::from_center_size(pos2(c.x, c.y + r * 0.14), vec2(r * 0.94, r * 0.66)),
                CornerRadius::same((r * 0.33) as u8),
                Color32::WHITE,
            );
            // Antenna
            let ast = Stroke::new(1.8_f32, Color32::WHITE);
            p.line_segment([pos2(c.x, c.y - r * 0.18), pos2(c.x + r * 0.10, c.y - r * 0.46)], ast);
            p.line_segment([pos2(c.x + r * 0.10, c.y - r * 0.46), pos2(c.x + r * 0.32, c.y - r * 0.40)], ast);
            p.circle_filled(pos2(c.x + r * 0.36, c.y - r * 0.40), r * 0.10, Color32::WHITE);
            // Eyes + smile
            p.circle_filled(pos2(c.x - r * 0.18, c.y + r * 0.10), r * 0.09, orange);
            p.circle_filled(pos2(c.x + r * 0.18, c.y + r * 0.10), r * 0.09, orange);
            let sm = Stroke::new(1.6_f32, orange);
            p.line_segment([pos2(c.x - r * 0.18, c.y + r * 0.28), pos2(c.x, c.y + r * 0.34)], sm);
            p.line_segment([pos2(c.x, c.y + r * 0.34), pos2(c.x + r * 0.18, c.y + r * 0.28)], sm);
        }
    }
}
