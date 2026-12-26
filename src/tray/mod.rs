use crossbeam_channel::{unbounded, Receiver, Sender};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    ShowHide,
    PlayPause,
    NextTrack,
    PrevTrack,
    Quit,
}

/// Lightweight pure-Win32 System Tray icon (`Shell_NotifyIconW`) with zero extra crates.
pub struct TrayManager {
    rx: Receiver<TrayEvent>,
    #[cfg(windows)]
    stop_tx: Sender<()>,
}

impl TrayManager {
    pub fn new() -> Self {
        let (tx, rx) = unbounded();
        #[cfg(windows)]
        let (stop_tx, stop_rx) = unbounded();

        #[cfg(windows)]
        {
            std::thread::Builder::new()
                .name("ytm-tray".into())
                .spawn(move || {
                    win32_tray::run_tray_thread(tx, stop_rx);
                })
                .expect("Failed spawning tray thread");
        }
        #[cfg(not(windows))]
        {
            let _ = tx;
        }

        Self {
            rx,
            #[cfg(windows)]
            stop_tx,
        }
    }

    pub fn try_recv(&self) -> Option<TrayEvent> {
        self.rx.try_recv().ok()
    }
}

impl Drop for TrayManager {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            let _ = self.stop_tx.send(());
        }
    }
}

#[cfg(windows)]
mod win32_tray {
    use super::*;
    use std::cell::RefCell;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
        DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, PeekMessageW,
        PostMessageW, RegisterClassW, SetForegroundWindow, TrackPopupMenu, TranslateMessage,
        HICON, ICONINFO, MF_SEPARATOR, MF_STRING, MSG, PM_REMOVE, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
        WM_APP, WM_COMMAND, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
    };

    const WM_TRAY: u32 = WM_APP + 42;
    const CMD_SHOW: usize = 2001;
    const CMD_PLAY: usize = 2002;
    const CMD_NEXT: usize = 2003;
    const CMD_PREV: usize = 2004;
    const CMD_QUIT: usize = 2005;

    thread_local! {
        static TRAY_TX: RefCell<Option<Sender<TrayEvent>>> = const { RefCell::new(None) };
    }

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_TRAY => {
                let mouse_msg = (lparam & 0xFFFF) as u32;
                if mouse_msg == WM_LBUTTONUP || mouse_msg == WM_LBUTTONDBLCLK {
                    TRAY_TX.with(|c| {
                        if let Some(ref tx) = *c.borrow() {
                            let _ = tx.send(TrayEvent::ShowHide);
                        }
                    });
                } else if mouse_msg == WM_RBUTTONUP {
                    let menu = CreatePopupMenu();
                    if !menu.is_null() {
                        let s_show = wide("Show / Hide YouTube Music");
                        let s_play = wide("Play / Pause");
                        let s_next = wide("Next Track");
                        let s_prev = wide("Previous Track");
                        let s_quit = wide("Quit");
                        AppendMenuW(menu, MF_STRING, CMD_SHOW, s_show.as_ptr());
                        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                        AppendMenuW(menu, MF_STRING, CMD_PLAY, s_play.as_ptr());
                        AppendMenuW(menu, MF_STRING, CMD_NEXT, s_next.as_ptr());
                        AppendMenuW(menu, MF_STRING, CMD_PREV, s_prev.as_ptr());
                        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                        AppendMenuW(menu, MF_STRING, CMD_QUIT, s_quit.as_ptr());

                        let mut pt = POINT { x: 0, y: 0 };
                        GetCursorPos(&mut pt);
                        SetForegroundWindow(hwnd);
                        TrackPopupMenu(
                            menu,
                            TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                            pt.x,
                            pt.y,
                            0,
                            hwnd,
                            std::ptr::null(),
                        );
                        PostMessageW(hwnd, WM_NULL, 0, 0);
                        DestroyMenu(menu);
                    }
                }
                0
            }
            WM_COMMAND => {
                let id = wparam & 0xFFFF;
                let ev = match id {
                    CMD_SHOW => Some(TrayEvent::ShowHide),
                    CMD_PLAY => Some(TrayEvent::PlayPause),
                    CMD_NEXT => Some(TrayEvent::NextTrack),
                    CMD_PREV => Some(TrayEvent::PrevTrack),
                    CMD_QUIT => Some(TrayEvent::Quit),
                    _ => None,
                };
                if let Some(ev) = ev {
                    TRAY_TX.with(|c| {
                        if let Some(ref tx) = *c.borrow() {
                            let _ = tx.send(ev);
                        }
                    });
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub fn run_tray_thread(tx: Sender<TrayEvent>, stop_rx: Receiver<()>) {
        TRAY_TX.with(|c| *c.borrow_mut() = Some(tx));

        let class_name = wide("YtmRustTrayWnd");
        let hinstance = unsafe { GetModuleHandleW(std::ptr::null()) };
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(tray_wnd_proc),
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
                0,
                class_name.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return;
        }

        let hicon = create_red_play_icon();
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = hicon;

        let tip = wide("YouTube Music");
        let len = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..len].copy_from_slice(&tip[..len]);

        unsafe {
            Shell_NotifyIconW(NIM_ADD, &nid);
        }

        loop {
            if stop_rx.try_recv().is_ok() {
                break;
            }
            let mut msg: MSG = unsafe { std::mem::zeroed() };
            while unsafe { PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) } != 0 {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(60));
        }

        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &nid);
            if !hicon.is_null() {
                DestroyIcon(hicon);
            }
            DestroyWindow(hwnd);
        }
    }

    /// Decode the official YouTube Music logo (`assets/ytm_logo_144.png`) into a crisp
    /// 32×32 anti-aliased BGRA HICON for the Windows system tray.
    fn create_red_play_icon() -> HICON {
        const OFFICIAL_LOGO_PNG: &[u8] = include_bytes!("../../assets/ytm_logo_144.png");
        let size = 32i32;
        let rgba_img = match image::load_from_memory(OFFICIAL_LOGO_PNG) {
            Ok(img) => img
                .resize_exact(size as u32, size as u32, image::imageops::FilterType::Lanczos3)
                .to_rgba8(),
            Err(_) => return std::ptr::null_mut(),
        };

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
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
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let hbm_color = CreateDIBSection(
                std::ptr::null_mut(),
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            if hbm_color.is_null() || bits.is_null() {
                return std::ptr::null_mut();
            }

            let src = rgba_img.as_raw();
            let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, (size * size * 4) as usize);
            for i in (0..pixels.len()).step_by(4) {
                // Convert RGBA -> BGRA for Windows 32-bit alpha HICON
                pixels[i] = src[i + 2];
                pixels[i + 1] = src[i + 1];
                pixels[i + 2] = src[i];
                pixels[i + 3] = src[i + 3];
            }

            let hbm_mask = CreateBitmap(size, size, 1, 1, std::ptr::null());
            let info = ICONINFO {
                fIcon: 1,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: hbm_mask,
                hbmColor: hbm_color,
            };
            let icon = CreateIconIndirect(&info);
            DeleteObject(hbm_color);
            DeleteObject(hbm_mask);
            icon
        }
    }
}
