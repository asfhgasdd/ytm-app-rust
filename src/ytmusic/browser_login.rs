use base64::Engine;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const GOOGLE_YTM_LOGIN_URL: &str = "https://accounts.google.com/ServiceLogin?service=youtube&uilel=3&passive=true&continue=https%3A%2F%2Fmusic.youtube.com%2F&hl=en";

/// Result of a completed interactive Google Sign-In session.
#[derive(Debug, Clone)]
pub struct BrowserLoginResult {
    pub cookie_header: String,
    pub auth_user_index: u8,
}

/// Find an installed Chromium-based browser on Windows (Edge is pre-installed on Windows 10/11).
pub fn find_system_browser() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    let pf86 = std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into());
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();

    // Prefer Edge or Chrome (both natively trusted by accounts.google.com)
    candidates.push(PathBuf::from(&pf86).join(r"Microsoft\Edge\Application\msedge.exe"));
    candidates.push(PathBuf::from(&pf).join(r"Microsoft\Edge\Application\msedge.exe"));
    candidates.push(PathBuf::from(&pf).join(r"Google\Chrome\Application\chrome.exe"));
    candidates.push(PathBuf::from(&pf86).join(r"Google\Chrome\Application\chrome.exe"));
    if !local.is_empty() {
        candidates.push(PathBuf::from(&local).join(r"Google\Chrome\Application\chrome.exe"));
        candidates.push(PathBuf::from(&local).join(r"BraveSoftware\Brave-Browser\Application\brave.exe"));
    }
    candidates.push(PathBuf::from(&pf).join(r"BraveSoftware\Brave-Browser\Application\brave.exe"));

    candidates.into_iter().find(|p| p.exists())
}

fn pick_free_loopback_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("Failed allocating loopback port: {e}"))?;
    listener
        .local_addr()
        .map(|a| a.port())
        .map_err(|e| format!("Failed reading loopback port: {e}"))
}

/// Launch a clean, isolated, zero-VRAM (`--disable-gpu`) Google Sign-In popup window,
/// wait for the user to finish logging in normally (including 2FA / Passkey), capture
/// the YouTube Music session cookies automatically, close the window, and clean up.
pub async fn run_interactive_google_login(
    http: reqwest::Client,
    cancel: Arc<AtomicBool>,
) -> Result<BrowserLoginResult, String> {
    let browser_exe = find_system_browser().ok_or_else(|| {
        "Could not find Microsoft Edge or Google Chrome on this PC to open the Google Sign-In window."
            .to_string()
    })?;

    let port = pick_free_loopback_port()?;
    let nonce: u32 = rand::random();
    let tmp_dir = std::env::temp_dir().join(format!(
        "ytm-rust-signin-{}-{}",
        std::process::id(),
        nonce
    ));
    std::fs::create_dir_all(&tmp_dir)
        .map_err(|e| format!("Failed creating temporary sign-in profile: {e}"))?;

    let mut cmd = std::process::Command::new(&browser_exe);
    cmd.arg(format!("--user-data-dir={}", tmp_dir.display()))
        .arg(format!("--remote-debugging-port={port}"))
        .arg(format!("--app={GOOGLE_YTM_LOGIN_URL}"))
        .arg("--window-size=480,680")
        .arg("--disable-gpu")
        .arg("--disable-extensions")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-sync")
        .arg("--disable-features=msEdgeAccountConsistency,EnableBoundSessionCredentials,DeviceBoundSessions")
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed opening sign-in window: {e}"))?;

    // Wait for CDP endpoint to come online (up to 12 seconds)
    let version_url = format!("http://127.0.0.1:{port}/json/version");
    let list_url = format!("http://127.0.0.1:{port}/json");
    let start = Instant::now();
    let mut ws_url: Option<String> = None;

    while start.elapsed() < Duration::from_secs(12) {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            cleanup_temp_dir(&tmp_dir);
            return Err("Sign-in cancelled.".into());
        }
        if let Ok(Some(_)) = child.try_wait() {
            cleanup_temp_dir(&tmp_dir);
            return Err("Sign-in window was closed.".into());
        }
        if let Ok(resp) = http.get(&version_url).timeout(Duration::from_secs(1)).send().await {
            if let Ok(v) = resp.json::<Value>().await {
                if let Some(u) = v.get("webSocketDebuggerUrl").and_then(|x| x.as_str()) {
                    ws_url = Some(u.to_string());
                    break;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    let Some(ws_url) = ws_url else {
        let _ = child.kill();
        cleanup_temp_dir(&tmp_dir);
        return Err("Sign-in window did not respond. Please try again.".into());
    };

    // Connect lightweight pure-Rust RFC 6455 WebSocket to the loopback CDP browser target
    let mut cdp = match CdpWsClient::connect(&ws_url).await {
        Ok(c) => c,
        Err(e) => {
            let _ = child.kill();
            cleanup_temp_dir(&tmp_dir);
            return Err(format!("Failed attaching to sign-in window: {e}"));
        }
    };

    let mut req_id = 1u64;
    let deadline = Instant::now() + Duration::from_secs(300); // 5 minutes for email/password/2FA
    let mut landed_on_ytm_at: Option<Instant> = None;
    let mut result: Result<BrowserLoginResult, String> =
        Err("Sign-in timed out. Please try again.".into());

    while Instant::now() < deadline {
        if cancel.load(Ordering::Relaxed) {
            result = Err("Sign-in cancelled.".into());
            break;
        }

        // Check if user closed the sign-in window
        let mut on_ytm = false;
        let mut has_any_page = false;
        match http.get(&list_url).timeout(Duration::from_secs(2)).send().await {
            Ok(resp) => {
                if let Ok(targets) = resp.json::<Value>().await {
                    if let Some(arr) = targets.as_array() {
                        for t in arr {
                            if t.get("type").and_then(|v| v.as_str()) == Some("page") {
                                has_any_page = true;
                                if let Some(u) = t.get("url").and_then(|v| v.as_str()) {
                                    if u.starts_with("https://music.youtube.com") {
                                        on_ytm = true;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Err(_) => {
                result = Err("Sign-in window was closed.".into());
                break;
            }
        }

        if !has_any_page {
            result = Err("Sign-in window was closed.".into());
            break;
        }

        if on_ytm {
            let landed = *landed_on_ytm_at.get_or_insert_with(Instant::now);
            // Give music.youtube.com ~600ms to finish setting any final cookies after redirect
            if landed.elapsed() >= Duration::from_millis(600) {
                req_id += 1;
                if let Ok(resp) = cdp.call(req_id, "Storage.getCookies", json!({})).await {
                    if let Some(cookie_header) = extract_ytm_cookie_header(&resp) {
                        result = Ok(BrowserLoginResult {
                            cookie_header,
                            auth_user_index: 0,
                        });
                        break;
                    }
                }
            }
        }

        tokio::time::sleep(Duration::from_millis(350)).await;
    }

    // Gracefully close the entire ephemeral browser instance so 0 background processes remain
    let _ = cdp.call(req_id + 1, "Browser.close", json!({})).await;
    drop(cdp);
    tokio::time::sleep(Duration::from_millis(350)).await;
    let _ = child.kill();
    let _ = child.wait();
    cleanup_temp_dir(&tmp_dir);

    result
}

/// Extract a deduplicated `Cookie` header for `music.youtube.com` / `.youtube.com` from CDP `Storage.getCookies`.
fn extract_ytm_cookie_header(cdp_resp: &Value) -> Option<String> {
    let cookies = cdp_resp.pointer("/result/cookies")?.as_array()?;
    let mut map = std::collections::BTreeMap::<String, String>::new();

    for c in cookies {
        let domain = c
            .get("domain")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_yt = domain == "music.youtube.com"
            || domain == ".music.youtube.com"
            || domain == ".youtube.com"
            || domain == "youtube.com";
        if !is_yt {
            continue;
        }
        let Some(name) = c.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(value) = c.get("value").and_then(|v| v.as_str()) else {
            continue;
        };
        if !name.is_empty() && !value.is_empty() {
            // Prefer exact music.youtube.com cookie if duplicate exists
            if domain.contains("music.youtube.com") || !map.contains_key(name) {
                map.insert(name.to_string(), value.to_string());
            }
        }
    }

    let has_sapisid = map.contains_key("SAPISID")
        || map.contains_key("__Secure-3PAPISID")
        || map.contains_key("__Secure-1PAPISID");
    let has_sid = map.contains_key("SID")
        || map.contains_key("__Secure-3PSID")
        || map.contains_key("LOGIN_INFO");

    if !has_sapisid || !has_sid {
        return None;
    }

    let header = map
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    Some(header)
}

fn cleanup_temp_dir(dir: &PathBuf) {
    for _ in 0..5 {
        if std::fs::remove_dir_all(dir).is_ok() || !dir.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

/// Minimal pure-Rust RFC 6455 WebSocket client for loopback CDP (`ws://127.0.0.1:<port>/...`).
struct CdpWsClient {
    stream: TcpStream,
}

impl CdpWsClient {
    async fn connect(ws_url: &str) -> Result<Self, String> {
        let rest = ws_url
            .strip_prefix("ws://")
            .ok_or_else(|| "Expected ws:// loopback URL".to_string())?;
        let (host_port, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };

        let mut stream = TcpStream::connect(host_port)
            .await
            .map_err(|e| format!("TCP connect failed: {e}"))?;

        let key_bytes: [u8; 16] = rand::random();
        let ws_key = base64::engine::general_purpose::STANDARD.encode(key_bytes);
        let handshake = format!(
            "GET {path} HTTP/1.1\r\n\
             Host: {host_port}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {ws_key}\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        stream
            .write_all(handshake.as_bytes())
            .await
            .map_err(|e| format!("WS handshake write failed: {e}"))?;

        // Read HTTP 101 response headers until \r\n\r\n
        let mut resp_buf = Vec::with_capacity(512);
        let mut byte = [0u8; 1];
        while !resp_buf.ends_with(b"\r\n\r\n") {
            stream
                .read_exact(&mut byte)
                .await
                .map_err(|e| format!("WS handshake read failed: {e}"))?;
            resp_buf.push(byte[0]);
            if resp_buf.len() > 8192 {
                return Err("WS handshake header too large".into());
            }
        }
        let header_str = String::from_utf8_lossy(&resp_buf);
        if !header_str.contains("101") {
            return Err(format!("WS upgrade rejected: {header_str}"));
        }

        Ok(Self { stream })
    }

    async fn call(&mut self, id: u64, method: &str, params: Value) -> Result<Value, String> {
        let payload = json!({
            "id": id,
            "method": method,
            "params": params
        })
        .to_string();

        self.send_text_frame(payload.as_bytes()).await?;

        // Read frames until we get the matching JSON-RPC response `id`
        for _ in 0..32 {
            let text = self.read_text_frame().await?;
            if let Ok(val) = serde_json::from_str::<Value>(&text) {
                if val.get("id").and_then(|v| v.as_u64()) == Some(id) {
                    return Ok(val);
                }
            }
        }
        Err("No matching CDP response received".into())
    }

    async fn send_text_frame(&mut self, data: &[u8]) -> Result<(), String> {
        let mask: [u8; 4] = rand::random();
        let mut frame = Vec::with_capacity(data.len() + 14);
        frame.push(0x81); // FIN + Text opcode

        let len = data.len();
        if len < 126 {
            frame.push(0x80 | (len as u8));
        } else if len <= 65535 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, &b) in data.iter().enumerate() {
            frame.push(b ^ mask[i & 3]);
        }

        self.stream
            .write_all(&frame)
            .await
            .map_err(|e| format!("WS send error: {e}"))
    }

    async fn read_text_frame(&mut self) -> Result<String, String> {
        let mut msg = Vec::new();
        loop {
            let mut hdr = [0u8; 2];
            self.stream
                .read_exact(&mut hdr)
                .await
                .map_err(|e| format!("WS read error: {e}"))?;
            let fin = (hdr[0] & 0x80) != 0;
            let opcode = hdr[0] & 0x0F;
            let masked = (hdr[1] & 0x80) != 0;
            let mut len = (hdr[1] & 0x7F) as usize;

            if len == 126 {
                let mut b = [0u8; 2];
                self.stream.read_exact(&mut b).await.map_err(|e| e.to_string())?;
                len = u16::from_be_bytes(b) as usize;
            } else if len == 127 {
                let mut b = [0u8; 8];
                self.stream.read_exact(&mut b).await.map_err(|e| e.to_string())?;
                len = u64::from_be_bytes(b) as usize;
            }

            let mut mask = [0u8; 4];
            if masked {
                self.stream.read_exact(&mut mask).await.map_err(|e| e.to_string())?;
            }

            let mut payload = vec![0u8; len];
            self.stream
                .read_exact(&mut payload)
                .await
                .map_err(|e| e.to_string())?;
            if masked {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= mask[i & 3];
                }
            }

            if opcode == 0x08 {
                return Err("WebSocket closed".into());
            }
            if opcode == 0x09 {
                // Ping -> reply with Pong
                let mut pong = vec![0x8A, 0x80];
                pong.extend_from_slice(&[0u8; 4]);
                let _ = self.stream.write_all(&pong).await;
                continue;
            }

            msg.extend_from_slice(&payload);
            if fin {
                return String::from_utf8(msg).map_err(|e| e.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_youtube_music_cookies_from_cdp_response() {
        let resp = json!({
            "id": 2,
            "result": {
                "cookies": [
                    { "domain": ".google.com", "name": "NID", "value": "ignored" },
                    { "domain": ".youtube.com", "name": "SAPISID", "value": "abc/123" },
                    { "domain": ".youtube.com", "name": "SID", "value": "sid_val" },
                    { "domain": "music.youtube.com", "name": "__Secure-3PAPISID", "value": "sec3p" }
                ]
            }
        });
        let hdr = extract_ytm_cookie_header(&resp).expect("should extract cookies");
        assert!(hdr.contains("SAPISID=abc/123"));
        assert!(hdr.contains("SID=sid_val"));
        assert!(hdr.contains("__Secure-3PAPISID=sec3p"));
        assert!(!hdr.contains("NID=ignored"));
    }

    #[test]
    fn live_cdp_websocket_connects_and_reads_cookies_and_closes_cleanly() {
        let Some(browser) = find_system_browser() else {
            return;
        };
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async move {
            let port = pick_free_loopback_port().unwrap();
            let tmp_dir = std::env::temp_dir().join(format!(
                "ytm_rust_cdp_test_{}_{}",
                std::process::id(),
                rand::random::<u32>()
            ));
            std::fs::create_dir_all(&tmp_dir).unwrap();

            let mut child = std::process::Command::new(&browser)
                .arg(format!("--user-data-dir={}", tmp_dir.display()))
                .arg(format!("--remote-debugging-port={port}"))
                .arg("--headless=new")
                .arg("--disable-gpu")
                .arg("--no-first-run")
                .arg("about:blank")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn browser");

            let http = reqwest::Client::new();
            let ver_url = format!("http://127.0.0.1:{port}/json/version");
            let mut ws_url = None;
            for _ in 0..25 {
                if let Ok(r) = http.get(&ver_url).send().await {
                    if let Ok(v) = r.json::<Value>().await {
                        if let Some(u) = v.get("webSocketDebuggerUrl").and_then(|s| s.as_str()) {
                            ws_url = Some(u.to_string());
                            break;
                        }
                    }
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            let ws_url = ws_url.expect("CDP /json/version should return webSocketDebuggerUrl");

            let mut cdp = CdpWsClient::connect(&ws_url)
                .await
                .expect("CdpWsClient RFC 6455 handshake should succeed");
            let resp = cdp
                .call(1, "Storage.getCookies", json!({}))
                .await
                .expect("Storage.getCookies should succeed over CDP WS");
            assert!(resp.pointer("/result/cookies").and_then(|v| v.as_array()).is_some());

            let _ = cdp.call(2, "Browser.close", json!({})).await;
            drop(cdp);
            tokio::time::sleep(Duration::from_millis(300)).await;
            let _ = child.kill();
            let _ = child.wait();
            cleanup_temp_dir(&tmp_dir);
        });
    }
}
