use crate::config::{KeyCombo, KeybindAction, KeybindEntry};
use crossbeam_channel::{unbounded, Receiver, Sender};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct HotkeyRegistrationReport {
    #[allow(dead_code)]
    pub active_count: usize,
    pub conflicts: Vec<(KeybindAction, String)>,
}

/// Optional system-wide global hotkey manager backed by Win32 `RegisterHotKey` on a
/// zero-CPU message-only background thread.
pub struct GlobalHotkeyManager {
    event_rx: Receiver<KeybindAction>,
    #[cfg(windows)]
    cmd_tx: Sender<HotkeyCommand>,
    #[cfg(windows)]
    report_rx: Receiver<HotkeyRegistrationReport>,
    last_report: HotkeyRegistrationReport,
    running: Arc<AtomicBool>,
}

#[cfg(windows)]
enum HotkeyCommand {
    Apply {
        enabled: bool,
        binds: BTreeMap<KeybindAction, KeybindEntry>,
    },
    Shutdown,
}

impl GlobalHotkeyManager {
    pub fn new() -> Self {
        let (event_tx, event_rx) = unbounded();
        let running = Arc::new(AtomicBool::new(true));

        #[cfg(windows)]
        let (cmd_tx, report_rx) = {
            let (cmd_tx, cmd_rx) = unbounded();
            let (report_tx, report_rx) = unbounded();
            let run_flag = Arc::clone(&running);
            std::thread::Builder::new()
                .name("ytm-global-hotkeys".into())
                .spawn(move || {
                    win32_hotkey_thread(cmd_rx, event_tx, report_tx, run_flag);
                })
                .expect("Failed spawning hotkey thread");
            (cmd_tx, report_rx)
        };

        Self {
            event_rx,
            #[cfg(windows)]
            cmd_tx,
            #[cfg(windows)]
            report_rx,
            last_report: HotkeyRegistrationReport {
                active_count: 0,
                conflicts: Vec::new(),
            },
            running,
        }
    }

    /// Re-register global hotkeys cleanly whenever settings change.
    pub fn apply(&mut self, enabled: bool, binds: &BTreeMap<KeybindAction, KeybindEntry>) {
        #[cfg(windows)]
        {
            let _ = self.cmd_tx.send(HotkeyCommand::Apply {
                enabled,
                binds: binds.clone(),
            });
            // Wait briefly for the immediate registration report
            if let Ok(rep) = self
                .report_rx
                .recv_timeout(std::time::Duration::from_millis(250))
            {
                self.last_report = rep;
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (enabled, binds);
        }
    }

    pub fn report(&self) -> &HotkeyRegistrationReport {
        &self.last_report
    }

    pub fn try_recv_action(&self) -> Option<KeybindAction> {
        #[cfg(windows)]
        while let Ok(rep) = self.report_rx.try_recv() {
            let _ = rep;
        }
        self.event_rx.try_recv().ok()
    }
}

impl Drop for GlobalHotkeyManager {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        #[cfg(windows)]
        {
            let _ = self.cmd_tx.send(HotkeyCommand::Shutdown);
        }
    }
}

#[cfg(windows)]
fn win32_hotkey_thread(
    cmd_rx: Receiver<HotkeyCommand>,
    event_tx: Sender<KeybindAction>,
    report_tx: Sender<HotkeyRegistrationReport>,
    running: Arc<AtomicBool>,
) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        PeekMessageW, MSG, PM_REMOVE, WM_HOTKEY,
    };

    let mut registered_ids: Vec<i32> = Vec::new();
    let mut id_to_action: BTreeMap<i32, KeybindAction> = BTreeMap::new();

    while running.load(Ordering::Relaxed) {
        // Apply any pending command batches
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                HotkeyCommand::Shutdown => {
                    for id in registered_ids.drain(..) {
                        unsafe {
                            UnregisterHotKey(std::ptr::null_mut(), id);
                        }
                    }
                    return;
                }
                HotkeyCommand::Apply { enabled, binds } => {
                    for id in registered_ids.drain(..) {
                        unsafe {
                            UnregisterHotKey(std::ptr::null_mut(), id);
                        }
                    }
                    id_to_action.clear();

                    let mut active_count = 0usize;
                    let mut conflicts = Vec::new();

                    if enabled {
                        for (action, entry) in binds {
                            if !entry.enabled {
                                continue;
                            }
                            let Some(combo) = entry.combo else {
                                continue;
                            };
                            let mut mods = MOD_NOREPEAT;
                            if combo.ctrl {
                                mods |= MOD_CONTROL;
                            }
                            if combo.alt {
                                mods |= MOD_ALT;
                            }
                            if combo.shift {
                                mods |= MOD_SHIFT;
                            }
                            if combo.win {
                                mods |= MOD_WIN;
                            }

                            let id = action.hotkey_id();
                            let ok = unsafe { RegisterHotKey(std::ptr::null_mut(), id, mods, combo.vk) };
                            if ok != 0 {
                                registered_ids.push(id);
                                id_to_action.insert(id, action);
                                active_count += 1;
                            } else {
                                conflicts.push((
                                    action,
                                    format!("{} is already claimed by another app", combo.display()),
                                ));
                            }
                        }
                    }

                    let _ = report_tx.send(HotkeyRegistrationReport {
                        active_count,
                        conflicts,
                    });
                }
            }
        }

        // Pump thread hotkey messages cleanly
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), WM_HOTKEY, WM_HOTKEY, PM_REMOVE) }
            != 0
        {
            if msg.message == WM_HOTKEY {
                let id = msg.wParam as i32;
                if let Some(&action) = id_to_action.get(&id) {
                    let _ = event_tx.send(action);
                }
            }
        }

        // Low-overhead wait: if no hotkeys registered, block on cmd_rx (0% CPU!)
        if registered_ids.is_empty() {
            if let Ok(cmd) = cmd_rx.recv() {
                match cmd {
                    HotkeyCommand::Shutdown => return,
                    HotkeyCommand::Apply { enabled, binds } => {
                        let mut active_count = 0usize;
                        let mut conflicts = Vec::new();
                        if enabled {
                            for (action, entry) in binds {
                                if !entry.enabled {
                                    continue;
                                }
                                let Some(combo) = entry.combo else {
                                    continue;
                                };
                                let mut mods = MOD_NOREPEAT;
                                if combo.ctrl {
                                    mods |= MOD_CONTROL;
                                }
                                if combo.alt {
                                    mods |= MOD_ALT;
                                }
                                if combo.shift {
                                    mods |= MOD_SHIFT;
                                }
                                if combo.win {
                                    mods |= MOD_WIN;
                                }
                                let id = action.hotkey_id();
                                let ok = unsafe {
                                    RegisterHotKey(std::ptr::null_mut(), id, mods, combo.vk)
                                };
                                if ok != 0 {
                                    registered_ids.push(id);
                                    id_to_action.insert(id, action);
                                    active_count += 1;
                                } else {
                                    conflicts.push((
                                        action,
                                        format!(
                                            "{} is already claimed by another app",
                                            combo.display()
                                        ),
                                    ));
                                }
                            }
                        }
                        let _ = report_tx.send(HotkeyRegistrationReport {
                            active_count,
                            conflicts,
                        });
                    }
                }
            } else {
                return;
            }
        } else {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }

    for id in registered_ids {
        unsafe {
            UnregisterHotKey(std::ptr::null_mut(), id);
        }
    }
}

/// Map a winit `KeyCode` + modifier state to our persistent Win32 `KeyCombo`.
pub fn winit_key_to_combo(
    key: winit::keyboard::KeyCode,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
) -> Option<KeyCombo> {
    use winit::keyboard::KeyCode as K;

    let (vk, name): (u32, &str) = match key {
        K::KeyA => (0x41, "A"),
        K::KeyB => (0x42, "B"),
        K::KeyC => (0x43, "C"),
        K::KeyD => (0x44, "D"),
        K::KeyE => (0x45, "E"),
        K::KeyF => (0x46, "F"),
        K::KeyG => (0x47, "G"),
        K::KeyH => (0x48, "H"),
        K::KeyI => (0x49, "I"),
        K::KeyJ => (0x4A, "J"),
        K::KeyK => (0x4B, "K"),
        K::KeyL => (0x4C, "L"),
        K::KeyM => (0x4D, "M"),
        K::KeyN => (0x4E, "N"),
        K::KeyO => (0x4F, "O"),
        K::KeyP => (0x50, "P"),
        K::KeyQ => (0x51, "Q"),
        K::KeyR => (0x52, "R"),
        K::KeyS => (0x53, "S"),
        K::KeyT => (0x54, "T"),
        K::KeyU => (0x55, "U"),
        K::KeyV => (0x56, "V"),
        K::KeyW => (0x57, "W"),
        K::KeyX => (0x58, "X"),
        K::KeyY => (0x59, "Y"),
        K::KeyZ => (0x5A, "Z"),
        K::Digit0 => (0x30, "0"),
        K::Digit1 => (0x31, "1"),
        K::Digit2 => (0x32, "2"),
        K::Digit3 => (0x33, "3"),
        K::Digit4 => (0x34, "4"),
        K::Digit5 => (0x35, "5"),
        K::Digit6 => (0x36, "6"),
        K::Digit7 => (0x37, "7"),
        K::Digit8 => (0x38, "8"),
        K::Digit9 => (0x39, "9"),
        K::Space => (0x20, "Space"),
        K::ArrowLeft => (0x25, "Left"),
        K::ArrowUp => (0x26, "Up"),
        K::ArrowRight => (0x27, "Right"),
        K::ArrowDown => (0x28, "Down"),
        K::F1 => (0x70, "F1"),
        K::F2 => (0x71, "F2"),
        K::F3 => (0x72, "F3"),
        K::F4 => (0x73, "F4"),
        K::F5 => (0x74, "F5"),
        K::F6 => (0x75, "F6"),
        K::F7 => (0x76, "F7"),
        K::F8 => (0x77, "F8"),
        K::F9 => (0x78, "F9"),
        K::F10 => (0x79, "F10"),
        K::F11 => (0x7A, "F11"),
        K::F12 => (0x7B, "F12"),
        K::Numpad0 => (0x60, "Num0"),
        K::Numpad1 => (0x61, "Num1"),
        K::Numpad2 => (0x62, "Num2"),
        K::Numpad3 => (0x63, "Num3"),
        K::Numpad4 => (0x64, "Num4"),
        K::Numpad5 => (0x65, "Num5"),
        K::Numpad6 => (0x66, "Num6"),
        K::Numpad7 => (0x67, "Num7"),
        K::Numpad8 => (0x68, "Num8"),
        K::Numpad9 => (0x69, "Num9"),
        K::NumpadAdd => (0x6B, "Num+"),
        K::NumpadSubtract => (0x6D, "Num-"),
        K::Minus => (0xBD, "-"),
        K::Equal => (0xBB, "="),
        K::BracketLeft => (0xDB, "["),
        K::BracketRight => (0xDD, "]"),
        K::Comma => (0xBC, ","),
        K::Period => (0xBE, "."),
        K::Slash => (0xBF, "/"),
        K::Home => (0x24, "Home"),
        K::End => (0x23, "End"),
        K::PageUp => (0x21, "PgUp"),
        K::PageDown => (0x22, "PgDn"),
        K::Insert => (0x2D, "Ins"),
        K::Delete => (0x2E, "Del"),
        K::MediaPlayPause => (0xB3, "MediaPlayPause"),
        K::MediaTrackNext => (0xB0, "MediaNext"),
        K::MediaTrackPrevious => (0xB1, "MediaPrev"),
        K::MediaStop => (0xB2, "MediaStop"),
        K::AudioVolumeUp => (0xAF, "VolumeUp"),
        K::AudioVolumeDown => (0xAE, "VolumeDown"),
        K::AudioVolumeMute => (0xAD, "VolumeMute"),
        _ => return None,
    };

    Some(KeyCombo {
        ctrl,
        alt,
        shift,
        win,
        vk,
        key_name: name.to_string(),
    })
}
