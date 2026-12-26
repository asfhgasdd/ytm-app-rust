use crate::config::{PopupPosition, PopupSettings};
use crate::images::DecodedThumb;
use crossbeam_channel::{unbounded, Receiver, Sender};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct PopupPayload {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub is_offline: bool,
    pub is_playing: bool,
    pub accent_rgb: [u8; 3],
    pub art: Option<DecodedThumb>,
    pub settings: PopupSettings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupAction {
    PrevTrack,
    PlayPause,
    NextTrack,
    FocusApp,
}

enum PopupCommand {
    Show(PopupPayload),
    UpdatePlaying(bool),
    Hide,
    Shutdown,
}

/// Non-native, zero-VRAM, focus-safe floating song-change notification overlay.
/// Rendered 100% on CPU via `tiny-skia` + `fontdue` into a Win32 layered window
/// (`WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`) using
/// GDI `UpdateLayeredWindow`.
pub struct SongPopupManager {
    cmd_tx: Sender<PopupCommand>,
    action_rx: Receiver<PopupAction>,
}

impl SongPopupManager {
    pub fn new() -> Self {
        let (cmd_tx, cmd_rx) = unbounded();
        let (action_tx, action_rx) = unbounded();

        #[cfg(windows)]
        {
            std::thread::Builder::new()
                .name("ytm-song-popup".into())
                .spawn(move || {
                    win32_popup::run_popup_thread(cmd_rx, action_tx);
                })
                .expect("Failed spawning popup notification thread");
        }
        #[cfg(not(windows))]
        {
            let _ = (cmd_rx, action_tx);
        }

        Self { cmd_tx, action_rx }
    }

    pub fn show(&self, payload: PopupPayload) {
        let _ = self.cmd_tx.send(PopupCommand::Show(payload));
    }

    pub fn update_playing(&self, is_playing: bool) {
        let _ = self.cmd_tx.send(PopupCommand::UpdatePlaying(is_playing));
    }

    pub fn hide(&self) {
        let _ = self.cmd_tx.send(PopupCommand::Hide);
    }

    pub fn try_recv_action(&self) -> Option<PopupAction> {
        self.action_rx.try_recv().ok()
    }
}

impl Drop for SongPopupManager {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(PopupCommand::Shutdown);
    }
}

#[cfg(windows)]
mod win32_popup {
    use super::*;
    use crate::fonts::{font_has_glyph, global_font_vault, FontVault, SharedFont};
    use ab_glyph::{point, Font, FontRef, PxScale, ScaleFont};
    use std::cell::RefCell;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
        AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
        GetWindowRect, PeekMessageW, RegisterClassW, SetWindowPos, ShowWindow,
        SystemParametersInfoW, TranslateMessage, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW,
        HWND_TOPMOST, MA_NOACTIVATE, MSG, PM_REMOVE, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_SHOWWINDOW,
        SW_HIDE, ULW_ALPHA, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, HTCLIENT,
    };

    const CARD_W: i32 = 384;
    const CARD_H: i32 = 112;
    const PAD: i32 = 12; // Room for soft drop shadow
    const WIN_W: i32 = CARD_W + PAD * 2;
    const WIN_H: i32 = CARD_H + PAD * 2;

    // Interactive button hitboxes (in window coordinates)
    const BTN_CLOSE: (i32, i32, i32, i32) = (PAD + CARD_W - 28, PAD + 8, PAD + CARD_W - 6, PAD + 30);
    const BTN_PREV: (i32, i32, i32, i32) = (PAD + 98, PAD + 74, PAD + 128, PAD + 98);
    const BTN_PLAY: (i32, i32, i32, i32) = (PAD + 134, PAD + 74, PAD + 166, PAD + 98);
    const BTN_NEXT: (i32, i32, i32, i32) = (PAD + 172, PAD + 74, PAD + 202, PAD + 98);

    thread_local! {
        static CLICK_TX: RefCell<Option<Sender<(i32, i32)>>> = const { RefCell::new(None) };
    }

    unsafe extern "system" fn popup_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_NCHITTEST => HTCLIENT as LRESULT,
            WM_LBUTTONUP => {
                let x = (lparam & 0xFFFF) as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                CLICK_TX.with(|cell| {
                    if let Some(ref tx) = *cell.borrow() {
                        let _ = tx.send((x, y));
                    }
                });
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    struct Fonts {
        bold_chain: Vec<SharedFont>,
        regular_chain: Vec<SharedFont>,
    }

    impl Fonts {
        fn load() -> Self {
            // Share zero-copy `Arc<FontData>` handles from global FontVault (0 MB duplicate font RAM!)
            let shared: Vec<SharedFont> = global_font_vault().entries().to_vec();
            let mut bold_chain = Vec::with_capacity(shared.len() + 1);
            if let Some(bold) = FontVault::load_bold_primary() {
                bold_chain.push(bold);
            }
            bold_chain.extend(shared.iter().cloned());
            Self {
                bold_chain,
                regular_chain: shared,
            }
        }
    }

    pub fn run_popup_thread(cmd_rx: Receiver<PopupCommand>, action_tx: Sender<PopupAction>) {
        // Lazy-load popup fonts only when the first notification is displayed to keep startup RAM minimal
        let mut fonts: Option<Fonts> = None;
        let (click_tx, click_rx) = unbounded::<(i32, i32)>();
        CLICK_TX.with(|c| *c.borrow_mut() = Some(click_tx));

        let class_name: Vec<u16> = OsStr::new("YtmRustSongPopupWnd")
            .encode_wide()
            .chain(Some(0))
            .collect();
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(popup_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        unsafe {
            RegisterClassW(&wc);
        }

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                WIN_W,
                WIN_H,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            log::error!("Failed creating popup notification HWND");
            return;
        }

        let mut active: Option<PopupPayload> = None;
        let mut shown_at = Instant::now();
        let mut elapsed_visible = Duration::ZERO;
        let mut last_tick = Instant::now();
        let mut fading_out = false;
        let mut fade_start = Instant::now();
        let mut is_visible = false;

        loop {
            // When hidden, block completely on cmd_rx => 0.0% CPU!
            if !is_visible {
                match cmd_rx.recv() {
                    Ok(PopupCommand::Shutdown) | Err(_) => break,
                    Ok(PopupCommand::Hide) => continue,
                    Ok(PopupCommand::UpdatePlaying(p)) => {
                        if let Some(ref mut a) = active {
                            a.is_playing = p;
                        }
                        continue;
                    }
                    Ok(PopupCommand::Show(payload)) => {
                        active = Some(payload);
                        shown_at = Instant::now();
                        elapsed_visible = Duration::ZERO;
                        last_tick = Instant::now();
                        fading_out = false;
                        is_visible = true;
                        unsafe {
                            SetWindowPos(
                                hwnd,
                                HWND_TOPMOST,
                                0,
                                0,
                                WIN_W,
                                WIN_H,
                                SWP_NOACTIVATE | SWP_SHOWWINDOW,
                            );
                        }
                    }
                }
            }

            // Drain any new commands while visible
            while let Ok(cmd) = cmd_rx.try_recv() {
                match cmd {
                    PopupCommand::Shutdown => {
                        unsafe {
                            DestroyWindow(hwnd);
                        }
                        return;
                    }
                    PopupCommand::Hide => {
                        is_visible = false;
                        active = None;
                        unsafe {
                            ShowWindow(hwnd, SW_HIDE);
                        }
                    }
                    PopupCommand::UpdatePlaying(p) => {
                        if let Some(ref mut a) = active {
                            a.is_playing = p;
                        }
                    }
                    PopupCommand::Show(payload) => {
                        active = Some(payload);
                        shown_at = Instant::now();
                        elapsed_visible = Duration::ZERO;
                        last_tick = Instant::now();
                        fading_out = false;
                        is_visible = true;
                    }
                }
            }

            if !is_visible {
                continue;
            }

            // Pump Win32 messages for clicks without blocking
            let mut msg: MSG = unsafe { std::mem::zeroed() };
            while unsafe { PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) } != 0 {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            // Handle mouse clicks on interactive popup buttons
            let show_controls = active
                .as_ref()
                .map(|p| p.settings.show_controls)
                .unwrap_or(true);
            while let Ok((cx, cy)) = click_rx.try_recv() {
                if hit_rect(cx, cy, BTN_CLOSE) {
                    is_visible = false;
                    active = None;
                    unsafe {
                        ShowWindow(hwnd, SW_HIDE);
                    }
                    break;
                } else if show_controls && hit_rect(cx, cy, BTN_PREV) {
                    let _ = action_tx.send(PopupAction::PrevTrack);
                } else if show_controls && hit_rect(cx, cy, BTN_PLAY) {
                    let _ = action_tx.send(PopupAction::PlayPause);
                    if let Some(ref mut a) = active {
                        a.is_playing = !a.is_playing;
                    }
                } else if show_controls && hit_rect(cx, cy, BTN_NEXT) {
                    let _ = action_tx.send(PopupAction::NextTrack);
                } else {
                    let _ = action_tx.send(PopupAction::FocusApp);
                }
            }

            if !is_visible {
                continue;
            }

            let Some(ref payload) = active else {
                is_visible = false;
                continue;
            };

            // Determine cursor hover (pauses auto-dismiss while hovering!)
            let (hovered, local_cursor) = cursor_in_window(hwnd);
            let now = Instant::now();
            let dt = now.saturating_duration_since(last_tick);
            last_tick = now;

            let total_dur = Duration::from_secs_f32(payload.settings.duration_secs.clamp(2.0, 15.0));
            if !hovered && !fading_out {
                elapsed_visible += dt;
                if elapsed_visible >= total_dur {
                    fading_out = true;
                    fade_start = now;
                }
            } else if hovered && fading_out {
                // Cancel fade-out if user moved mouse back over popup
                fading_out = false;
                elapsed_visible = total_dur.saturating_sub(Duration::from_millis(800));
            }

            // Compute animation alpha & slide offset
            let enter_t = (now.saturating_duration_since(shown_at).as_secs_f32() / 0.20).clamp(0.0, 1.0);
            let ease_out = 1.0 - (1.0 - enter_t).powi(3);
            let fade_out_alpha = if fading_out {
                let ft = (now.saturating_duration_since(fade_start).as_secs_f32() / 0.25).clamp(0.0, 1.0);
                if ft >= 1.0 {
                    is_visible = false;
                    active = None;
                    unsafe {
                        ShowWindow(hwnd, SW_HIDE);
                    }
                    continue;
                }
                1.0 - ft
            } else {
                1.0
            };

            let alpha_mul = (ease_out * fade_out_alpha * payload.settings.opacity.clamp(0.5, 1.0)).clamp(0.0, 1.0);
            let progress_remaining = (1.0 - elapsed_visible.as_secs_f32() / total_dur.as_secs_f32()).clamp(0.0, 1.0);

            // Render card on CPU via tiny-skia + fontdue
            let loaded_fonts = fonts.get_or_insert_with(Fonts::load);
            if let Some(pixmap) = render_popup_card(payload, loaded_fonts, progress_remaining, local_cursor) {
                let (wx, wy) = compute_window_pos(payload.settings.position, ease_out);
                present_layered_pixmap(hwnd, &pixmap, wx, wy, (alpha_mul * 255.0) as u8);
            }

            // ~30 FPS only during brief 4-second popup display (0% CPU the rest of the time)
            std::thread::sleep(Duration::from_millis(32));
        }

        unsafe {
            DestroyWindow(hwnd);
        }
    }

    fn hit_rect(x: i32, y: i32, r: (i32, i32, i32, i32)) -> bool {
        x >= r.0 && x <= r.2 && y >= r.1 && y <= r.3
    }

    fn cursor_in_window(hwnd: HWND) -> (bool, Option<(i32, i32)>) {
        let mut pt = POINT { x: 0, y: 0 };
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe {
            if GetCursorPos(&mut pt) != 0 && GetWindowRect(hwnd, &mut rect) != 0 {
                if pt.x >= rect.left
                    && pt.x <= rect.right
                    && pt.y >= rect.top
                    && pt.y <= rect.bottom
                {
                    return (true, Some((pt.x - rect.left, pt.y - rect.top)));
                }
            }
        }
        (false, None)
    }

    fn compute_window_pos(pos: PopupPosition, ease_out: f32) -> (i32, i32) {
        let mut work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        unsafe {
            SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut _ as _, 0);
        }
        let margin = 14;
        let slide = ((1.0 - ease_out) * 28.0) as i32;

        match pos {
            PopupPosition::BottomRight => (
                work.right - WIN_W - margin + slide,
                work.bottom - WIN_H - margin,
            ),
            PopupPosition::BottomLeft => (
                work.left + margin - slide,
                work.bottom - WIN_H - margin,
            ),
            PopupPosition::TopRight => (
                work.right - WIN_W - margin + slide,
                work.top + margin,
            ),
            PopupPosition::TopLeft => (work.left + margin - slide, work.top + margin),
        }
    }

    fn render_popup_card(
        payload: &PopupPayload,
        fonts: &Fonts,
        progress_remaining: f32,
        cursor: Option<(i32, i32)>,
    ) -> Option<Pixmap> {
        let mut pixmap = Pixmap::new(WIN_W as u32, WIN_H as u32)?;
        let [ar, ag, ab] = payload.accent_rgb;

        // 1. Soft layered drop shadow (pure CPU vector)
        for i in 0..4 {
            let expand = (4 - i) as f32 * 2.2;
            let alpha = 0.06 + (i as f32) * 0.03;
            let mut sp = Paint::default();
            sp.set_color(Color::from_rgba(0.0, 0.0, 0.0, alpha)?);
            sp.anti_alias = true;
            if let Some(path) = rounded_rect_path(
                PAD as f32 - expand * 0.4,
                PAD as f32 + 3.0 - expand * 0.2,
                CARD_W as f32 + expand * 0.8,
                CARD_H as f32 + expand * 0.8,
                16.0,
            ) {
                pixmap.fill_path(&path, &sp, FillRule::Winding, Transform::identity(), None);
            }
        }

        // 2. Card body (#141418) + subtle hairline border (#2F2F3A)
        let card_path = rounded_rect_path(
            PAD as f32,
            PAD as f32,
            CARD_W as f32,
            CARD_H as f32,
            18.0,
        )?;
        let mut bg = Paint::default();
        bg.set_color_rgba8(20, 20, 24, 248);
        bg.anti_alias = true;
        pixmap.fill_path(&card_path, &bg, FillRule::Winding, Transform::identity(), None);

        let mut border = Paint::default();
        border.set_color_rgba8(54, 54, 66, 220);
        border.anti_alias = true;
        let stroke = Stroke {
            width: 1.2,
            ..Default::default()
        };
        pixmap.stroke_path(&card_path, &border, &stroke, Transform::identity(), None);

        // 3. Left accent stripe (3px rounded vertical pill)
        if let Some(bar) = rounded_rect_path(
            PAD as f32 + 1.0,
            PAD as f32 + 14.0,
            3.0,
            CARD_H as f32 - 28.0,
            1.5,
        ) {
            let mut ap = Paint::default();
            ap.set_color_rgba8(ar, ag, ab, 255);
            pixmap.fill_path(&bar, &ap, FillRule::Winding, Transform::identity(), None);
        }

        // 4. Album artwork (76x76 nicely rounded square at left)
        let art_x = PAD + 14;
        let art_y = PAD + 18;
        let art_size = 76;
        if let Some(ref art) = payload.art {
            blit_rounded_art(&mut pixmap, art, art_x, art_y, art_size, 12);
        } else if let Some(ph) =
            rounded_rect_path(art_x as f32, art_y as f32, art_size as f32, art_size as f32, 12.0)
        {
            let mut ph_paint = Paint::default();
            ph_paint.set_color_rgba8(34, 34, 42, 255);
            pixmap.fill_path(&ph, &ph_paint, FillRule::Winding, Transform::identity(), None);
            // Draw minimal music note bars inside placeholder
            let mut note_p = Paint::default();
            note_p.set_color_rgba8(ar, ag, ab, 230);
            if let Some(r1) = Rect::from_xywh((art_x + 25) as f32, (art_y + 24) as f32, 6.0, 28.0) {
                pixmap.fill_rect(r1, &note_p, Transform::identity(), None);
            }
            if let Some(r2) = Rect::from_xywh((art_x + 37) as f32, (art_y + 18) as f32, 6.0, 34.0) {
                pixmap.fill_rect(r2, &note_p, Transform::identity(), None);
            }
            if let Some(r3) = Rect::from_xywh((art_x + 49) as f32, (art_y + 30) as f32, 6.0, 22.0) {
                pixmap.fill_rect(r3, &note_p, Transform::identity(), None);
            }
        }

        // 5. Status pill ("OFFLINE" or "NOW PLAYING")
        let (pill_text, pill_bg) = if payload.is_offline {
            ("OFFLINE", [22, 163, 74, 52])
        } else {
            ("NOW PLAYING", [ar, ag, ab, 52])
        };
        let pill_w = if payload.is_offline { 58.0 } else { 86.0 };
        if let Some(pill) = rounded_rect_path(PAD as f32 + 100.0, PAD as f32 + 12.0, pill_w, 16.0, 8.0) {
            let mut pp = Paint::default();
            pp.set_color_rgba8(pill_bg[0], pill_bg[1], pill_bg[2], pill_bg[3]);
            pixmap.fill_path(&pill, &pp, FillRule::Winding, Transform::identity(), None);
        }
        if !fonts.bold_chain.is_empty() {
            let tc = if payload.is_offline {
                [110, 231, 183]
            } else {
                [
                    ar.saturating_add(40),
                    ag.saturating_add(40),
                    ab.saturating_add(40),
                ]
            };
            draw_text(
                &mut pixmap,
                &fonts.bold_chain,
                pill_text,
                9.5,
                PAD + 108,
                PAD + 15,
                200,
                tc,
            );
        }

        // 6. Close "×" button (top right)
        let close_hover = cursor.map(|(x, y)| hit_rect(x, y, BTN_CLOSE)).unwrap_or(false);
        if close_hover {
            if let Some(cb) = rounded_rect_path(
                BTN_CLOSE.0 as f32,
                BTN_CLOSE.1 as f32,
                (BTN_CLOSE.2 - BTN_CLOSE.0) as f32,
                (BTN_CLOSE.3 - BTN_CLOSE.1) as f32,
                10.0,
            ) {
                let mut cp = Paint::default();
                cp.set_color_rgba8(255, 255, 255, 28);
                pixmap.fill_path(&cb, &cp, FillRule::Winding, Transform::identity(), None);
            }
        }
        draw_close_x(&mut pixmap, BTN_CLOSE.0 + 6, BTN_CLOSE.1 + 6, if close_hover { 245 } else { 155 });

        // 7. Title & Artist text (full multi-script fallback, auto-ellipsized cleanly to fit card width)
        let text_x = PAD + 100;
        let max_text_w = CARD_W - 114;
        if !fonts.bold_chain.is_empty() {
            draw_text(
                &mut pixmap,
                &fonts.bold_chain,
                &payload.title,
                14.5,
                text_x,
                PAD + 33,
                max_text_w,
                [248, 248, 252],
            );
        }
        if !fonts.regular_chain.is_empty() {
            let sub = match &payload.album {
                Some(alb) if !alb.is_empty() => format!("{}  •  {}", payload.artist, alb),
                _ => payload.artist.clone(),
            };
            draw_text(
                &mut pixmap,
                &fonts.regular_chain,
                &sub,
                12.0,
                text_x,
                PAD + 53,
                max_text_w,
                [172, 174, 186],
            );
        }

        // 8. Interactive quick controls (Prev / Play-Pause / Next)
        if payload.settings.show_controls {
            draw_control_btn(&mut pixmap, BTN_PREV, cursor, [255, 255, 255, 24], |pm, cx, cy| {
                draw_prev_icon(pm, cx, cy);
            });
            draw_control_btn(&mut pixmap, BTN_PLAY, cursor, [ar, ag, ab, 210], |pm, cx, cy| {
                if payload.is_playing {
                    draw_pause_icon(pm, cx, cy);
                } else {
                    draw_play_icon(pm, cx, cy);
                }
            });
            draw_control_btn(&mut pixmap, BTN_NEXT, cursor, [255, 255, 255, 24], |pm, cx, cy| {
                draw_next_icon(pm, cx, cy);
            });
        }

        // 9. Bottom auto-dismiss countdown progress bar
        let bar_w = (CARD_W as f32 - 28.0) * progress_remaining.clamp(0.0, 1.0);
        if bar_w >= 2.0 {
            if let Some(pr) = rounded_rect_path(
                PAD as f32 + 14.0,
                PAD as f32 + CARD_H as f32 - 5.0,
                bar_w,
                2.5,
                1.25,
            ) {
                let mut pp = Paint::default();
                pp.set_color_rgba8(ar, ag, ab, 220);
                pixmap.fill_path(&pr, &pp, FillRule::Winding, Transform::identity(), None);
            }
        }

        Some(pixmap)
    }

    fn draw_control_btn<F>(
        pixmap: &mut Pixmap,
        rect: (i32, i32, i32, i32),
        cursor: Option<(i32, i32)>,
        hover_rgba: [u8; 4],
        draw_icon: F,
    ) where
        F: FnOnce(&mut Pixmap, f32, f32),
    {
        let hovered = cursor.map(|(x, y)| hit_rect(x, y, rect)).unwrap_or(false);
        let bg_a = if hovered { hover_rgba[3].max(42) } else { 18 };
        if let Some(p) = rounded_rect_path(
            rect.0 as f32,
            rect.1 as f32,
            (rect.2 - rect.0) as f32,
            (rect.3 - rect.1) as f32,
            10.0,
        ) {
            let mut paint = Paint::default();
            paint.set_color_rgba8(hover_rgba[0], hover_rgba[1], hover_rgba[2], bg_a);
            pixmap.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
        }
        let cx = (rect.0 + rect.2) as f32 * 0.5;
        let cy = (rect.1 + rect.3) as f32 * 0.5;
        draw_icon(pixmap, cx, cy);
    }

    fn draw_play_icon(pm: &mut Pixmap, cx: f32, cy: f32) {
        let mut pb = PathBuilder::new();
        pb.move_to(cx - 3.5, cy - 5.0);
        pb.line_to(cx + 5.0, cy);
        pb.line_to(cx - 3.5, cy + 5.0);
        pb.close();
        if let Some(p) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color_rgba8(245, 245, 250, 255);
            paint.anti_alias = true;
            pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }

    fn draw_pause_icon(pm: &mut Pixmap, cx: f32, cy: f32) {
        let mut paint = Paint::default();
        paint.set_color_rgba8(245, 245, 250, 255);
        if let Some(r1) = Rect::from_xywh(cx - 4.0, cy - 5.0, 2.8, 10.0) {
            pm.fill_rect(r1, &paint, Transform::identity(), None);
        }
        if let Some(r2) = Rect::from_xywh(cx + 1.2, cy - 5.0, 2.8, 10.0) {
            pm.fill_rect(r2, &paint, Transform::identity(), None);
        }
    }

    fn draw_next_icon(pm: &mut Pixmap, cx: f32, cy: f32) {
        let mut pb = PathBuilder::new();
        pb.move_to(cx - 5.0, cy - 4.5);
        pb.line_to(cx + 2.0, cy);
        pb.line_to(cx - 5.0, cy + 4.5);
        pb.close();
        let mut paint = Paint::default();
        paint.set_color_rgba8(230, 232, 240, 245);
        paint.anti_alias = true;
        if let Some(p) = pb.finish() {
            pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
        }
        if let Some(r) = Rect::from_xywh(cx + 2.5, cy - 4.5, 2.2, 9.0) {
            pm.fill_rect(r, &paint, Transform::identity(), None);
        }
    }

    fn draw_prev_icon(pm: &mut Pixmap, cx: f32, cy: f32) {
        let mut pb = PathBuilder::new();
        pb.move_to(cx + 5.0, cy - 4.5);
        pb.line_to(cx - 2.0, cy);
        pb.line_to(cx + 5.0, cy + 4.5);
        pb.close();
        let mut paint = Paint::default();
        paint.set_color_rgba8(230, 232, 240, 245);
        paint.anti_alias = true;
        if let Some(p) = pb.finish() {
            pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
        }
        if let Some(r) = Rect::from_xywh(cx - 4.7, cy - 4.5, 2.2, 9.0) {
            pm.fill_rect(r, &paint, Transform::identity(), None);
        }
    }

    fn draw_close_x(pm: &mut Pixmap, x: i32, y: i32, alpha: u8) {
        let mut pb = PathBuilder::new();
        pb.move_to(x as f32, y as f32);
        pb.line_to((x + 9) as f32, (y + 9) as f32);
        pb.move_to((x + 9) as f32, y as f32);
        pb.line_to(x as f32, (y + 9) as f32);
        if let Some(p) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color_rgba8(220, 222, 232, alpha);
            paint.anti_alias = true;
            let stroke = Stroke {
                width: 1.6,
                ..Default::default()
            };
            pm.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
        }
    }

    fn blit_rounded_art(
        pm: &mut Pixmap,
        art: &DecodedThumb,
        dx: i32,
        dy: i32,
        size: i32,
        radius: i32,
    ) {
        if art.width == 0 || art.height == 0 {
            return;
        }
        let pm_w = pm.width() as i32;
        let pm_h = pm.height() as i32;
        let data = pm.data_mut();
        let r_f = radius as f32;

        for y in 0..size {
            let py = dy + y;
            if py < 0 || py >= pm_h {
                continue;
            }
            let sy = ((y as usize) * art.height / (size as usize)).min(art.height - 1);
            for x in 0..size {
                let px = dx + x;
                if px < 0 || px >= pm_w {
                    continue;
                }
                // Rounded corner coverage
                let cx = if x < radius {
                    radius - 1 - x
                } else if x >= size - radius {
                    x - (size - radius)
                } else {
                    0
                };
                let cy = if y < radius {
                    radius - 1 - y
                } else if y >= size - radius {
                    y - (size - radius)
                } else {
                    0
                };
                if cx > 0 && cy > 0 {
                    let dist = ((cx * cx + cy * cy) as f32).sqrt();
                    if dist > r_f + 0.5 {
                        continue;
                    }
                }
                let sx = ((x as usize) * art.width / (size as usize)).min(art.width - 1);
                let src_idx = (sy * art.width + sx) * 4;
                let dst_idx = (py as usize * pm_w as usize + px as usize) * 4;
                let sr = art.rgba[src_idx];
                let sg = art.rgba[src_idx + 1];
                let sb = art.rgba[src_idx + 2];
                // tiny-skia Pixmap stores premultiplied RGBA
                data[dst_idx] = sr;
                data[dst_idx + 1] = sg;
                data[dst_idx + 2] = sb;
                data[dst_idx + 3] = 255;
            }
        }
    }

    fn pick_font<'a>(fonts: &'a [FontRef<'a>], ch: char) -> &'a FontRef<'a> {
        fonts
            .iter()
            .find(|f| font_has_glyph(f, ch))
            .unwrap_or(&fonts[0])
    }

    fn draw_text(
        pm: &mut Pixmap,
        shared_fonts: &[SharedFont],
        text: &str,
        px_size: f32,
        x0: i32,
        y0: i32,
        max_w: i32,
        rgb: [u8; 3],
    ) {
        let fonts: Vec<FontRef<'_>> = shared_fonts
            .iter()
            .filter_map(|sf| FontRef::try_from_slice_and_index(&sf.data.font, sf.data.index).ok())
            .collect();
        if fonts.is_empty() {
            return;
        }
        let pm_w = pm.width() as i32;
        let pm_h = pm.height() as i32;
        let data = pm.data_mut();
        let scale = PxScale::from(px_size);
        let baseline = y0 as f32 + fonts[0].as_scaled(scale).ascent();
        let mut pen_x = x0 as f32;
        let limit_x = (x0 + max_w) as f32;

        let ellipsis_font = pick_font(&fonts, '…');
        let ellipsis_w = ellipsis_font
            .as_scaled(scale)
            .h_advance(ellipsis_font.glyph_id('…'))
            .max(px_size * 0.6);

        let chars: Vec<char> = text.chars().collect();
        for (idx, &ch) in chars.iter().enumerate() {
            let font = pick_font(&fonts, ch);
            let scaled = font.as_scaled(scale);
            let adv = scaled.h_advance(font.glyph_id(ch));
            let remaining_after = idx + 1 < chars.len();
            let (draw_ch, draw_font) =
                if remaining_after && pen_x + adv + ellipsis_w > limit_x {
                    ('…', ellipsis_font)
                } else {
                    (ch, font)
                };

            let glyph = draw_font
                .glyph_id(draw_ch)
                .with_scale_and_position(scale, point(pen_x, baseline));
            if let Some(outlined) = draw_font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                let gx = bounds.min.x.floor() as i32;
                let gy = bounds.min.y.floor() as i32;
                outlined.draw(|rx, ry, c| {
                    let cov = (c.clamp(0.0, 1.0) * 255.0).round() as u32;
                    if cov == 0 {
                        return;
                    }
                    let px = gx + rx as i32;
                    let py = gy + ry as i32;
                    if px < 0 || px >= pm_w || py < 0 || py >= pm_h {
                        return;
                    }
                    let dst_i = (py as usize * pm_w as usize + px as usize) * 4;
                    let inv = 255 - cov;
                    let dr = data[dst_i] as u32;
                    let dg = data[dst_i + 1] as u32;
                    let db = data[dst_i + 2] as u32;
                    let da = data[dst_i + 3] as u32;

                    data[dst_i] = ((rgb[0] as u32 * cov + dr * inv + 127) / 255).min(255) as u8;
                    data[dst_i + 1] = ((rgb[1] as u32 * cov + dg * inv + 127) / 255).min(255) as u8;
                    data[dst_i + 2] = ((rgb[2] as u32 * cov + db * inv + 127) / 255).min(255) as u8;
                    data[dst_i + 3] = (cov + (da * inv + 127) / 255).min(255) as u8;
                });
            }

            if draw_ch == '…' && ch != '…' {
                break;
            }
            pen_x += draw_font.as_scaled(scale).h_advance(draw_font.glyph_id(draw_ch));
            if pen_x > limit_x {
                break;
            }
        }
    }

    fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
        let r = r.min(w * 0.5).min(h * 0.5);
        let mut pb = PathBuilder::new();
        pb.move_to(x + r, y);
        pb.line_to(x + w - r, y);
        pb.quad_to(x + w, y, x + w, y + r);
        pb.line_to(x + w, y + h - r);
        pb.quad_to(x + w, y + h, x + w - r, y + h);
        pb.line_to(x + r, y + h);
        pb.quad_to(x, y + h, x, y + h - r);
        pb.line_to(x, y + r);
        pb.quad_to(x, y, x + r, y);
        pb.close();
        pb.finish()
    }

    /// Present premultiplied RGBA Pixmap to Win32 layered window via pure GDI (0 VRAM!).
    fn present_layered_pixmap(hwnd: HWND, pixmap: &Pixmap, x: i32, y: i32, global_alpha: u8) {
        let w = pixmap.width() as i32;
        let h = pixmap.height() as i32;
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [unsafe { std::mem::zeroed() }],
        };

        unsafe {
            let mem_dc = CreateCompatibleDC(std::ptr::null_mut());
            if mem_dc.is_null() {
                return;
            }
            let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            let hbm = CreateDIBSection(
                mem_dc,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits_ptr,
                std::ptr::null_mut(),
                0,
            );
            if hbm.is_null() || bits_ptr.is_null() {
                DeleteDC(mem_dc);
                return;
            }

            // Convert tiny-skia premultiplied RGBA -> Win32 GDI premultiplied BGRA
            let src = pixmap.data();
            let dst = std::slice::from_raw_parts_mut(bits_ptr as *mut u8, src.len());
            for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                d[0] = s[2]; // B
                d[1] = s[1]; // G
                d[2] = s[0]; // R
                d[3] = s[3]; // A
            }

            let old_bm = SelectObject(mem_dc, hbm);
            let dst_pt = POINT { x, y };
            let size = SIZE { cx: w, cy: h };
            let src_pt = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: global_alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };

            UpdateLayeredWindow(
                hwnd,
                std::ptr::null_mut(),
                &dst_pt,
                &size,
                mem_dc,
                &src_pt,
                0,
                &blend,
                ULW_ALPHA,
            );

            SelectObject(mem_dc, old_bm);
            DeleteObject(hbm);
            DeleteDC(mem_dc);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn renders_multilingual_popup_card_with_low_ram() {
            let fonts = Fonts::load();
            let payload = PopupPayload {
                title: "ワールドイズマイン - 初音ミク / 아이유 / فيروز".to_string(),
                artist: "ryo (supercell), Hatsune Miku".to_string(),
                album: Some("Magical Mirai 2021".to_string()),
                is_offline: false,
                is_playing: true,
                accent_rgb: [255, 0, 51],
                art: None,
                settings: PopupSettings::default(),
            };
            let pm = render_popup_card(&payload, &fonts, 0.75, None)
                .expect("popup card should render");
            assert_eq!(pm.width(), WIN_W as u32);
            assert_eq!(pm.height(), WIN_H as u32);
        }
    }
}
