use crate::model::Track;
use crossbeam_channel::{unbounded, Receiver, Sender};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Well-known YouTube Music Discord Application ID (user can override in Settings).
pub const DEFAULT_DISCORD_CLIENT_ID: &str = "1312516397622857728";

#[derive(Debug, Clone)]
pub struct PresenceUpdate {
    pub track: Option<Track>,
    pub is_playing: bool,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub show_buttons: bool,
}

enum RpcCmd {
    Configure { enabled: bool, client_id: String },
    Update(PresenceUpdate),
    Shutdown,
}

/// 100% pure-Rust Discord Rich Presence client over Windows Named Pipes (`\\.\pipe\discord-ipc-0..9`).
/// Off by default: spawns zero background work and touches zero pipes unless enabled by the user.
pub struct DiscordRpcManager {
    tx: Sender<RpcCmd>,
    connected: Arc<AtomicBool>,
    enabled: bool,
}

impl DiscordRpcManager {
    pub fn new(enabled: bool, client_id: String) -> Self {
        let (tx, rx) = unbounded();
        let connected = Arc::new(AtomicBool::new(false));
        let conn_worker = Arc::clone(&connected);

        let init_id = normalize_client_id(&client_id);
        let _ = tx.send(RpcCmd::Configure {
            enabled,
            client_id: init_id,
        });

        thread::Builder::new()
            .name("ytm-discord-rpc".into())
            .spawn(move || rpc_worker_loop(rx, conn_worker))
            .expect("Failed spawning Discord RPC thread");

        Self {
            tx,
            connected,
            enabled,
        }
    }

    pub fn configure(&mut self, enabled: bool, client_id: &str) {
        self.enabled = enabled;
        let _ = self.tx.send(RpcCmd::Configure {
            enabled,
            client_id: normalize_client_id(client_id),
        });
    }

    pub fn update(&self, update: PresenceUpdate) {
        if !self.enabled {
            return;
        }
        let _ = self.tx.send(RpcCmd::Update(update));
    }

    pub fn is_connected(&self) -> bool {
        self.enabled && self.connected.load(Ordering::Relaxed)
    }
}

impl Drop for DiscordRpcManager {
    fn drop(&mut self) {
        let _ = self.tx.send(RpcCmd::Shutdown);
    }
}

fn normalize_client_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        DEFAULT_DISCORD_CLIENT_ID.to_string()
    } else {
        trimmed.to_string()
    }
}

fn rpc_worker_loop(rx: Receiver<RpcCmd>, connected: Arc<AtomicBool>) {
    let mut enabled = false;
    let mut client_id = DEFAULT_DISCORD_CLIENT_ID.to_string();
    let mut last_presence: Option<PresenceUpdate> = None;
    let mut pipe: Option<DiscordPipe> = None;
    let mut nonce_counter = 1u64;

    loop {
        // When disabled, block completely on rx => 0.0% CPU, 0 pipe handles!
        let cmd_opt = if !enabled {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        } else {
            // Wake every 5s when enabled & disconnected to retry Discord cleanly, or immediately on command
            let timeout = if pipe.is_some() {
                Duration::from_secs(30)
            } else {
                Duration::from_secs(5)
            };
            match rx.recv_timeout(timeout) {
                Ok(c) => Some(c),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => None,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            }
        };

        let mut needs_send = false;
        if let Some(cmd) = cmd_opt {
            match cmd {
                RpcCmd::Shutdown => {
                    if let Some(ref mut p) = pipe {
                        let _ = send_clear_activity(p, &mut nonce_counter);
                    }
                    connected.store(false, Ordering::Relaxed);
                    break;
                }
                RpcCmd::Configure {
                    enabled: new_en,
                    client_id: new_id,
                } => {
                    let id_changed = new_id != client_id;
                    client_id = new_id;
                    if !new_en {
                        if let Some(ref mut p) = pipe.take() {
                            let _ = send_clear_activity(p, &mut nonce_counter);
                        }
                        connected.store(false, Ordering::Relaxed);
                        enabled = false;
                        continue;
                    }
                    enabled = true;
                    if id_changed {
                        pipe = None;
                        connected.store(false, Ordering::Relaxed);
                    }
                    needs_send = true;
                }
                RpcCmd::Update(upd) => {
                    last_presence = Some(upd);
                    needs_send = true;
                }
            }
        }

        if !enabled {
            continue;
        }

        // Connect to Discord IPC pipe if not connected yet
        if pipe.is_none() {
            if let Some(p) = DiscordPipe::connect(&client_id) {
                pipe = Some(p);
                connected.store(true, Ordering::Relaxed);
                needs_send = true;
            } else {
                connected.store(false, Ordering::Relaxed);
                continue;
            }
        }

        if needs_send {
            if let Some(ref mut p) = pipe {
                let res = match last_presence.as_ref() {
                    Some(upd) if upd.track.is_some() => {
                        send_set_activity(p, upd, &mut nonce_counter)
                    }
                    _ => send_clear_activity(p, &mut nonce_counter),
                };
                if res.is_err() {
                    pipe = None;
                    connected.store(false, Ordering::Relaxed);
                }
            }
        }
    }
}

fn send_clear_activity(pipe: &mut DiscordPipe, nonce: &mut u64) -> Result<(), String> {
    *nonce += 1;
    let payload = json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": std::process::id(),
            "activity": null
        },
        "nonce": format!("ytm-clear-{}", *nonce)
    });
    pipe.send_frame(1, &payload)?;
    let _ = pipe.read_frame();
    Ok(())
}

fn send_set_activity(
    pipe: &mut DiscordPipe,
    upd: &PresenceUpdate,
    nonce: &mut u64,
) -> Result<(), String> {
    let Some(ref track) = upd.track else {
        return send_clear_activity(pipe, nonce);
    };
    *nonce += 1;

    let details = clamp_rpc_str(&track.title, 128);
    let mut state_text = track.artist_display();
    if !upd.is_playing {
        state_text.push_str("  •  Paused");
    } else if let Some(ref alb) = track.album {
        if !alb.is_empty() && alb != &track.title {
            state_text.push_str("  •  ");
            state_text.push_str(alb);
        }
    }
    let state = clamp_rpc_str(&state_text, 128);

    let mut activity = json!({
        "type": 2, // Listening
        "status_display_type": 1,
        "details": details,
        "state": state,
        "instance": false
    });

    // Cover art URL (Discord natively loads https:// cover images in Rich Presence)
    let mut assets = serde_json::Map::new();
    if let Some(ref url) = track.thumbnail_url {
        if url.starts_with("https://") {
            assets.insert("large_image".into(), Value::String(url.clone()));
        }
    }
    let large_text = track
        .album
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("YouTube Music");
    assets.insert(
        "large_text".into(),
        Value::String(clamp_rpc_str(large_text, 128)),
    );
    activity["assets"] = Value::Object(assets);

    // Live animated progress bar on Discord when actively playing
    if upd.is_playing {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let start_ms = now_ms - (upd.position_secs.max(0.0) * 1000.0) as i64;
        if upd.duration_secs > 1.0 {
            let end_ms = start_ms + (upd.duration_secs * 1000.0) as i64;
            activity["timestamps"] = json!({ "start": start_ms, "end": end_ms });
        } else {
            activity["timestamps"] = json!({ "start": start_ms });
        }
    }

    // Optional "Listen on YouTube Music" button for online YTM tracks
    if upd.show_buttons && track.video_id.len() == 11 && !track.video_id.starts_with("local_") {
        activity["buttons"] = json!([
            {
                "label": "Listen on YouTube Music",
                "url": format!("https://music.youtube.com/watch?v={}", track.video_id)
            }
        ]);
    }

    let payload = json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": std::process::id(),
            "activity": activity
        },
        "nonce": format!("ytm-set-{}", *nonce)
    });
    pipe.send_frame(1, &payload)?;
    let _ = pipe.read_frame();
    Ok(())
}

fn clamp_rpc_str(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() < 2 {
        return format!("{trimmed}  ");
    }
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

struct DiscordPipe {
    #[cfg(windows)]
    file: std::fs::File,
}

impl DiscordPipe {
    #[cfg(windows)]
    fn connect(client_id: &str) -> Option<Self> {
        use std::fs::OpenOptions;
        for idx in 0..10 {
            let path = format!(r"\\.\pipe\discord-ipc-{idx}");
            if let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) {
                let mut p = Self { file };
                let handshake = json!({
                    "v": 1,
                    "client_id": client_id
                });
                if p.send_frame(0, &handshake).is_ok() && p.read_frame().is_ok() {
                    return Some(p);
                }
            }
        }
        None
    }

    #[cfg(not(windows))]
    fn connect(_client_id: &str) -> Option<Self> {
        None
    }

    #[cfg(windows)]
    fn send_frame(&mut self, opcode: u32, payload: &Value) -> Result<(), String> {
        let bytes = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
        let mut packet = Vec::with_capacity(8 + bytes.len());
        packet.extend_from_slice(&opcode.to_le_bytes());
        packet.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        packet.extend_from_slice(&bytes);
        self.file
            .write_all(&packet)
            .map_err(|e| format!("Discord IPC write error: {e}"))?;
        let _ = self.file.flush();
        Ok(())
    }

    #[cfg(not(windows))]
    fn send_frame(&mut self, _opcode: u32, _payload: &Value) -> Result<(), String> {
        Err("Unsupported OS".into())
    }

    #[cfg(windows)]
    fn read_frame(&mut self) -> Result<(u32, Value), String> {
        let mut hdr = [0u8; 8];
        self.file
            .read_exact(&mut hdr)
            .map_err(|e| format!("Discord IPC header read error: {e}"))?;
        let opcode = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let len = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
        if len > 1024 * 1024 {
            return Err("Discord IPC frame too large".into());
        }
        let mut body = vec![0u8; len];
        self.file
            .read_exact(&mut body)
            .map_err(|e| format!("Discord IPC body read error: {e}"))?;
        let val: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        Ok((opcode, val))
    }

    #[cfg(not(windows))]
    fn read_frame(&mut self) -> Result<(u32, Value), String> {
        Err("Unsupported OS".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_client_id_and_clamps_rpc_strings() {
        assert_eq!(normalize_client_id(""), DEFAULT_DISCORD_CLIENT_ID);
        assert_eq!(normalize_client_id("abc"), DEFAULT_DISCORD_CLIENT_ID);
        assert_eq!(normalize_client_id("123456789012345678"), "123456789012345678");
        assert_eq!(clamp_rpc_str("A", 128).len(), 3);
        let long = "x".repeat(200);
        assert_eq!(clamp_rpc_str(&long, 128).chars().count(), 128);
    }
}
