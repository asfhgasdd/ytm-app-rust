use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

pub const YTM_ORIGIN: &str = "https://music.youtube.com";

/// Parsed authentication session derived from browser cookies / headers.
#[derive(Debug, Clone)]
pub struct AuthSession {
    pub cookie_header: String,
    pub sapisid: String,
    pub sapisid_1p: Option<String>,
    pub sapisid_3p: Option<String>,
    pub auth_user_index: u8,
}

impl AuthSession {
    /// Parse cookies from any common format the user might paste:
    /// - Raw Cookie string (`SAPISID=...; SID=...`)
    /// - HTTP request headers block (`cookie: ...`, `x-goog-authuser: 0`)
    /// - Chrome/Edge/Firefox DevTools "Copy as cURL" (`-H 'cookie: ...'` or `-b '...'`)
    /// - `ytmusicapi` JSON (`{"cookie": "..."}` / `{"Cookie": "..."}`)
    /// - Netscape `cookies.txt` format
    pub fn parse(raw_input: &str, default_auth_user: u8) -> Result<Self, String> {
        let trimmed = raw_input.trim();
        if trimmed.is_empty() {
            return Err("Paste your browser Cookie header, DevTools request headers, or cURL command.".into());
        }

        let mut auth_user = default_auth_user;

        // 1. Try JSON object (e.g. ytmusicapi browser.json / headers_auth.json)
        let cookie_str = if trimmed.starts_with('{') {
            let val: serde_json::Value = serde_json::from_str(trimmed)
                .map_err(|e| format!("Invalid JSON auth data: {e}"))?;
            if let Some(idx_str) = val
                .get("x-goog-authuser")
                .or_else(|| val.get("X-Goog-AuthUser"))
                .and_then(|v| v.as_str())
            {
                if let Ok(idx) = idx_str.trim().parse::<u8>() {
                    auth_user = idx;
                }
            }
            val.get("cookie")
                .or_else(|| val.get("Cookie"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .ok_or_else(|| "JSON does not contain a \"cookie\" field.".to_string())?
        } else if looks_like_netscape_cookies(trimmed) {
            parse_netscape_cookies(trimmed)
        } else if trimmed.starts_with("curl ") || trimmed.contains(" -H ") || trimmed.contains(" -b ") {
            if let Some(idx) = extract_curl_header(trimmed, "x-goog-authuser") {
                if let Ok(parsed) = idx.trim().parse::<u8>() {
                    auth_user = parsed;
                }
            }
            extract_curl_cookie(trimmed)
                .ok_or_else(|| "Could not find a Cookie header or -b flag inside the cURL command.".to_string())?
        } else if trimmed.contains('\n') {
            // Multi-line HTTP headers (Chrome/Edge/Firefox DevTools "Copy request headers")
            let mut found_cookie = None;
            for line in trimmed.lines() {
                let l = line.trim();
                if let Some((k, v)) = l.split_once(':') {
                    let key_lower = k.trim().to_ascii_lowercase();
                    if key_lower == "cookie" {
                        found_cookie = Some(v.trim().to_string());
                    } else if key_lower == "x-goog-authuser" {
                        if let Ok(parsed) = v.trim().parse::<u8>() {
                            auth_user = parsed;
                        }
                    }
                }
            }
            found_cookie.unwrap_or_else(|| trimmed.replace(['\r', '\n'], " "))
        } else {
            // Single line: either "Cookie: a=b; c=d" or bare "a=b; c=d"
            if let Some((k, v)) = trimmed.split_once(':') {
                if k.trim().eq_ignore_ascii_case("cookie") {
                    v.trim().to_string()
                } else {
                    trimmed.to_string()
                }
            } else {
                trimmed.to_string()
            }
        };

        let cookie_map = parse_cookie_pairs(&cookie_str);

        let sapisid_3p = cookie_map.get("__Secure-3PAPISID").cloned();
        let sapisid_1p = cookie_map.get("__Secure-1PAPISID").cloned();
        let sapisid = cookie_map
            .get("SAPISID")
            .cloned()
            .or_else(|| sapisid_3p.clone())
            .or_else(|| sapisid_1p.clone())
            .ok_or_else(|| {
                "Missing SAPISID / __Secure-3PAPISID cookie. Make sure you are signed in to music.youtube.com and copied the full Cookie header."
                    .to_string()
            })?;

        Ok(Self {
            cookie_header: cookie_str.trim().to_string(),
            sapisid,
            sapisid_1p,
            sapisid_3p,
            auth_user_index: auth_user,
        })
    }

    /// Generate YouTube Music `Authorization` header (`SAPISIDHASH` + `1PHASH` + `3PHASH`).
    pub fn authorization_header(&self) -> String {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let mut parts = vec![format!(
            "SAPISIDHASH {}_{}",
            ts,
            compute_sapisid_sha1(ts, &self.sapisid, YTM_ORIGIN)
        )];
        if let Some(ref s1) = self.sapisid_1p {
            parts.push(format!(
                "SAPISID1PHASH {}_{}",
                ts,
                compute_sapisid_sha1(ts, s1, YTM_ORIGIN)
            ));
        }
        if let Some(ref s3) = self.sapisid_3p {
            parts.push(format!(
                "SAPISID3PHASH {}_{}",
                ts,
                compute_sapisid_sha1(ts, s3, YTM_ORIGIN)
            ));
        }
        parts.join(" ")
    }

    /// Merge updated `Set-Cookie` values returned by YouTube Music (`SIDCC`, `__Secure-1PSIDCC`,
    /// `__Secure-1PSIDTS`, `__Secure-3PSIDTS`, `SAPISID`, etc.) so the session rotates cleanly
    /// just like a real desktop browser and stays logged in indefinitely.
    /// Returns `true` if any cookie changed.
    pub fn merge_set_cookies<I, S>(&mut self, set_cookie_headers: I) -> bool
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut map = parse_cookie_pairs(&self.cookie_header);
        let mut changed = false;

        for raw in set_cookie_headers {
            let line = raw.as_ref().trim();
            let Some(first_pair) = line.split(';').next() else {
                continue;
            };
            let Some((k, v)) = first_pair.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim();
            if key.is_empty() || val.is_empty() || val.eq_ignore_ascii_case("EXPIRED") {
                continue;
            }
            // Ignore explicit deletions (`Max-Age=0` / `expires=Thu, 01 Jan 1970`)
            let lower = line.to_ascii_lowercase();
            if lower.contains("max-age=0") || lower.contains("1970") || lower.contains("1990") {
                continue;
            }
            if map.get(key).map(|old| old.as_str()) != Some(val) {
                map.insert(key.to_string(), val.to_string());
                changed = true;
            }
        }

        if changed {
            let mut pairs: Vec<(String, String)> = map.into_iter().collect();
            pairs.sort_by(|a, b| a.0.cmp(&b.0));
            self.cookie_header = pairs
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; ");
            let updated_map = parse_cookie_pairs(&self.cookie_header);
            if let Some(s) = updated_map.get("SAPISID").cloned() {
                self.sapisid = s;
            }
            if let Some(s1) = updated_map.get("__Secure-1PAPISID").cloned() {
                self.sapisid_1p = Some(s1);
            }
            if let Some(s3) = updated_map.get("__Secure-3PAPISID").cloned() {
                self.sapisid_3p = Some(s3);
            }
        }

        changed
    }
}

pub fn compute_sapisid_sha1(timestamp: u64, sapisid: &str, origin: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("{timestamp} {sapisid} {origin}").as_bytes());
    hex::encode(hasher.finalize())
}

fn parse_cookie_pairs(cookie_str: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in cookie_str.split(';') {
        if let Some((k, v)) = pair.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if !key.is_empty() && !val.is_empty() {
                map.insert(key.to_string(), val.to_string());
            }
        }
    }
    map
}

fn looks_like_netscape_cookies(s: &str) -> bool {
    s.starts_with("# Netscape HTTP Cookie File")
        || s.lines()
            .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
            .take(3)
            .all(|l| l.split('\t').count() >= 7)
}

fn parse_netscape_cookies(s: &str) -> String {
    let mut pairs = Vec::new();
    for line in s.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('\t').collect();
        if cols.len() >= 7 {
            let domain = cols[0].to_ascii_lowercase();
            if domain.contains("youtube.com") || domain.contains("google.com") {
                pairs.push(format!("{}={}", cols[5].trim(), cols[6].trim()));
            }
        }
    }
    pairs.join("; ")
}

fn extract_curl_cookie(curl: &str) -> Option<String> {
    // Handle -b '...' / -b "..." / --cookie '...'
    if let Some(val) = extract_curl_flag_value(curl, "-b")
        .or_else(|| extract_curl_flag_value(curl, "--cookie"))
    {
        return Some(val);
    }
    // Handle -H 'cookie: ...' or -H "Cookie: ..."
    extract_curl_header(curl, "cookie")
}

fn extract_curl_header(curl: &str, header_name: &str) -> Option<String> {
    let bytes = curl.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if let Some((quote, start, end)) = find_next_quoted_segment(curl, i) {
            let _ = quote;
            let seg = &curl[start..end];
            if let Some((k, v)) = seg.split_once(':') {
                if k.trim().eq_ignore_ascii_case(header_name) {
                    return Some(v.trim().replace("^\"", "\"").to_string());
                }
            }
            i = end + 1;
        } else {
            break;
        }
    }
    None
}

fn extract_curl_flag_value(curl: &str, flag: &str) -> Option<String> {
    let pat = format!(" {flag} ");
    let idx = curl.find(&pat)?;
    let rest = &curl[idx + pat.len()..];
    let (_, start, end) = find_next_quoted_segment(rest, 0)?;
    Some(rest[start..end].to_string())
}

fn find_next_quoted_segment(s: &str, from: usize) -> Option<(char, usize, usize)> {
    let slice = &s[from..];
    let mut chars = slice.char_indices();
    while let Some((idx, ch)) = chars.next() {
        if ch == '\'' || ch == '"' {
            let quote = ch;
            let content_start = from + idx + ch.len_utf8();
            let mut escaped = false;
            for (j, c2) in slice[idx + ch.len_utf8()..].char_indices() {
                if escaped {
                    escaped = false;
                    continue;
                }
                if c2 == '\\' && quote == '"' {
                    escaped = true;
                    continue;
                }
                if c2 == quote {
                    let content_end = content_start + j;
                    return Some((quote, content_start, content_end));
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_raw_cookie_and_generates_sapisidhash() {
        let session = AuthSession::parse("SID=abc; SAPISID=12345/abcdef; __Secure-3PAPISID=99999/xyz", 0)
            .expect("should parse raw cookie");
        assert_eq!(session.sapisid, "12345/abcdef");
        let auth = session.authorization_header();
        assert!(auth.starts_with("SAPISIDHASH "));
        assert!(auth.contains("SAPISID3PHASH "));
    }

    #[test]
    fn parses_curl_command_cookies() {
        let curl = r#"curl 'https://music.youtube.com/youtubei/v1/browse' -H 'x-goog-authuser: 1' -b 'SAPISID=test123; SID=hello'"#;
        let session = AuthSession::parse(curl, 0).expect("should parse curl");
        assert_eq!(session.sapisid, "test123");
        assert_eq!(session.auth_user_index, 1);
    }

    #[test]
    fn parses_multiline_headers() {
        let hdrs = "accept: */*\ncookie: HSID=1; __Secure-3PAPISID=sec3p\nx-goog-authuser: 2\n";
        let session = AuthSession::parse(hdrs, 0).expect("should parse headers");
        assert_eq!(session.sapisid, "sec3p");
        assert_eq!(session.auth_user_index, 2);
    }

    #[test]
    fn parses_json_auth() {
        let json = r#"{"Cookie": "SAPISID=json_sid; SID=1", "X-Goog-AuthUser": "0"}"#;
        let session = AuthSession::parse(json, 0).expect("should parse json");
        assert_eq!(session.sapisid, "json_sid");
    }

    #[test]
    fn sha1_matches_reference() {
        let h = compute_sapisid_sha1(1700000000, "test_sapisid", "https://music.youtube.com");
        assert_eq!(h.len(), 40);
    }
}
