use parking_lot::{Condvar, Mutex};
use reqwest::header::{RANGE, USER_AGENT};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use symphonia::core::io::MediaSource;

const CHUNK_SIZE: u64 = 512 * 1024; // 512 KB (~32s of 128 kbps audio per chunk)
const MAX_CACHED_CHUNKS: usize = 8; // Hard cap: 4 MB RAM max per active stream
const PREFETCH_AHEAD: u64 = 2; // Always keep next 2 chunks (~64s) prefetched in background!

struct ChunkStore {
    chunks: HashMap<u64, Vec<u8>>,
    lru: VecDeque<u64>,
    in_flight: HashSet<u64>,
    errors: HashMap<u64, (io::ErrorKind, String)>,
    total_len: u64,
    active_chunk: u64,
}

/// Seekable HTTP Range-backed MediaSource with **asynchronous lookahead prefetching**.
///
/// While Symphonia decodes chunk `N`, chunks `N + 1` and `N + 2` are downloaded concurrently
/// on the Tokio runtime into a bounded 4 MB LRU cache. Crossing chunk boundaries is an
/// instant `0 ms` memory read, eliminating mid-song audio cutouts completely.
pub struct HttpRangeMediaSource {
    client: reqwest::Client,
    rt: tokio::runtime::Handle,
    url: String,
    user_agent: String,
    pos: u64,
    chunk_size: u64,
    max_cached_chunks: usize,
    prefetch_ahead: u64,
    store: Arc<(Mutex<ChunkStore>, Condvar)>,
    cancel: Arc<AtomicBool>,
}

impl HttpRangeMediaSource {
    pub fn open(
        client: reqwest::Client,
        rt: tokio::runtime::Handle,
        url: String,
        user_agent: String,
        known_len: Option<u64>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        Self::open_with_tuning(
            client,
            rt,
            url,
            user_agent,
            known_len,
            cancel,
            CHUNK_SIZE,
            MAX_CACHED_CHUNKS,
            PREFETCH_AHEAD,
        )
    }

    /// Higher-throughput tuning for 1080p/1440p/4K video streams (2 MB chunks, 6 MB lookahead, 12 MB cap).
    pub fn open_for_video(
        client: reqwest::Client,
        rt: tokio::runtime::Handle,
        url: String,
        user_agent: String,
        known_len: Option<u64>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        Self::open_with_tuning(
            client,
            rt,
            url,
            user_agent,
            known_len,
            cancel,
            2 * 1024 * 1024,
            6,
            3,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn open_with_tuning(
        client: reqwest::Client,
        rt: tokio::runtime::Handle,
        url: String,
        user_agent: String,
        known_len: Option<u64>,
        cancel: Arc<AtomicBool>,
        chunk_size: u64,
        max_cached_chunks: usize,
        prefetch_ahead: u64,
    ) -> Result<Self, String> {
        let store = Arc::new((
            Mutex::new(ChunkStore {
                chunks: HashMap::new(),
                lru: VecDeque::new(),
                in_flight: HashSet::new(),
                errors: HashMap::new(),
                total_len: known_len.unwrap_or(0),
                active_chunk: 0,
            }),
            Condvar::new(),
        ));

        let mut src = Self {
            client,
            rt,
            url,
            user_agent,
            pos: 0,
            chunk_size,
            max_cached_chunks,
            prefetch_ahead,
            store,
            cancel,
        };

        // Fetch chunk 0 synchronously to validate stream & learn exact total_len,
        // while immediately kicking off background prefetch of chunks 1..=2!
        src.ensure_chunk(0)
            .map_err(|e| format!("Failed opening audio stream: {e}"))?;

        {
            let mut st = src.store.0.lock();
            if st.total_len == 0 {
                if let Some(first) = st.chunks.get(&0) {
                    st.total_len = first.len() as u64;
                }
            }
        }
        src.schedule_prefetch_from(0);
        Ok(src)
    }

    fn total_len(&self) -> u64 {
        self.store.0.lock().total_len
    }

    /// Spawn background prefetch tasks for the next `PREFETCH_AHEAD` chunks beyond `cur_chunk`.
    fn schedule_prefetch_from(&self, cur_chunk: u64) {
        if self.cancel.load(Ordering::Relaxed) {
            return;
        }
        let total_len = self.total_len();
        for delta in 1..=self.prefetch_ahead {
            let next_idx = cur_chunk + delta;
            if total_len > 0 && next_idx * self.chunk_size >= total_len {
                break;
            }
            self.spawn_chunk_fetch(next_idx);
        }
    }

    /// Ensure chunk `chunk_idx` is cached, spawning its fetch if needed and waiting on the
    /// condvar (never blocking other prefetches, and waking immediately on cancel).
    fn ensure_chunk(&mut self, chunk_idx: u64) -> io::Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Stream cancelled"));
        }

        {
            let mut st = self.store.0.lock();
            st.active_chunk = chunk_idx;
            if st.chunks.contains_key(&chunk_idx) {
                touch_chunk_lru(&mut st.lru, chunk_idx);
                return Ok(());
            }
            if st.total_len > 0 && chunk_idx * self.chunk_size >= st.total_len {
                return Ok(());
            }
            // Clear any stale error from a prior attempt on this chunk
            st.errors.remove(&chunk_idx);
        }

        self.spawn_chunk_fetch(chunk_idx);

        let (lock, cv) = &*self.store;
        let mut st = lock.lock();
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "Stream cancelled"));
            }
            if st.chunks.contains_key(&chunk_idx) {
                touch_chunk_lru(&mut st.lru, chunk_idx);
                return Ok(());
            }
            if let Some((kind, msg)) = st.errors.remove(&chunk_idx) {
                return Err(io::Error::new(kind, msg));
            }
            if !st.in_flight.contains(&chunk_idx) {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Chunk fetch finished without data",
                ));
            }
            cv.wait_for(&mut st, std::time::Duration::from_millis(80));
        }
    }

    fn spawn_chunk_fetch(&self, chunk_idx: u64) {
        let known_total = {
            let mut st = self.store.0.lock();
            if st.chunks.contains_key(&chunk_idx) || st.in_flight.contains(&chunk_idx) {
                return;
            }
            if st.total_len > 0 && chunk_idx * self.chunk_size >= st.total_len {
                return;
            }
            st.in_flight.insert(chunk_idx);
            st.errors.remove(&chunk_idx);
            st.total_len
        };

        let client = self.client.clone();
        let url = self.url.clone();
        let ua = self.user_agent.clone();
        let store = Arc::clone(&self.store);
        let cancel = Arc::clone(&self.cancel);
        let chunk_size = self.chunk_size;
        let max_cached_chunks = self.max_cached_chunks;

        self.rt.spawn(async move {
            let res = fetch_chunk_async(
                &client,
                &url,
                &ua,
                chunk_idx,
                chunk_size,
                known_total,
                &cancel,
            )
            .await;
            let (lock, cv) = &*store;
            let mut st = lock.lock();
            st.in_flight.remove(&chunk_idx);
            match res {
                Ok((assembled, discovered_total)) => {
                    if let Some(tot) = discovered_total {
                        if tot > 0 {
                            st.total_len = tot;
                        }
                    }
                    // Evict oldest chunk that isn't currently active or just fetched
                    while st.lru.len() >= max_cached_chunks {
                        let victim = st
                            .lru
                            .iter()
                            .copied()
                            .find(|&id| id != st.active_chunk && id != chunk_idx);
                        if let Some(evict) = victim {
                            st.lru.retain(|&id| id != evict);
                            st.chunks.remove(&evict);
                        } else {
                            break;
                        }
                    }
                    st.chunks.insert(chunk_idx, assembled);
                    touch_chunk_lru(&mut st.lru, chunk_idx);
                }
                Err(e) => {
                    st.errors.insert(chunk_idx, (e.kind(), e.to_string()));
                }
            }
            cv.notify_all();
        });
    }
}

fn touch_chunk_lru(lru: &mut VecDeque<u64>, chunk_idx: u64) {
    if lru.back() == Some(&chunk_idx) {
        return;
    }
    if let Some(pos) = lru.iter().position(|&id| id == chunk_idx) {
        lru.remove(pos);
    }
    lru.push_back(chunk_idx);
}

async fn fetch_chunk_async(
    client: &reqwest::Client,
    url: &str,
    ua: &str,
    chunk_idx: u64,
    chunk_size: u64,
    mut known_total: u64,
    cancel: &Arc<AtomicBool>,
) -> io::Result<(Vec<u8>, Option<u64>)> {
    let chunk_start = chunk_idx * chunk_size;
    if known_total > 0 && chunk_start >= known_total {
        return Ok((Vec::new(), Some(known_total)));
    }

    let mut assembled = Vec::with_capacity(chunk_size as usize);
    let mut discovered_total = if known_total > 0 {
        Some(known_total)
    } else {
        None
    };

    let mut sub_iters = 0usize;
    while sub_iters < 16 {
        sub_iters += 1;
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Stream cancelled"));
        }

        let target_len = if known_total > 0 {
            (known_total.saturating_sub(chunk_start)).min(chunk_size) as usize
        } else {
            chunk_size as usize
        };
        if assembled.len() >= target_len {
            break;
        }

        let req_start = chunk_start + assembled.len() as u64;
        let req_end = chunk_start + target_len as u64 - 1;
        if known_total > 0 && req_start >= known_total {
            break;
        }

        let (part, resp_total, was_full_200) =
            fetch_subrange_async(client, url, ua, req_start, req_end, cancel).await?;
        if let Some(tot) = resp_total {
            known_total = tot;
            discovered_total = Some(tot);
        }
        if part.is_empty() {
            break;
        }

        if was_full_200 && req_start == 0 {
            if known_total == 0 {
                known_total = part.len() as u64;
                discovered_total = Some(known_total);
            }
            let take = part.len().min(chunk_size as usize);
            assembled.extend_from_slice(&part[..take]);
            break;
        } else {
            let remaining = target_len.saturating_sub(assembled.len());
            let take = part.len().min(remaining);
            assembled.extend_from_slice(&part[..take]);
        }

        if known_total > 0 && (chunk_start + assembled.len() as u64) >= known_total {
            break;
        }
        if assembled.len() >= target_len {
            break;
        }
    }

    Ok((assembled, discovered_total))
}

async fn fetch_subrange_async(
    client: &reqwest::Client,
    url: &str,
    ua: &str,
    start: u64,
    end: u64,
    cancel: &Arc<AtomicBool>,
) -> io::Result<(Vec<u8>, Option<u64>, bool)> {
    let range_header = format!("bytes={start}-{end}");
    let mut last_err = String::new();
    let mut got_403 = false;

    for attempt in 0..5u64 {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Stream cancelled"));
        }

        let res = client
            .get(url)
            .header(USER_AGENT, ua)
            .header(RANGE, &range_header)
            .timeout(std::time::Duration::from_secs(16))
            .send()
            .await;

        match res {
            Ok(resp) if resp.status().is_success() => {
                let is_200 = resp.status() == reqwest::StatusCode::OK;
                let content_range_total = resp
                    .headers()
                    .get("content-range")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.rsplit('/').next())
                    .and_then(|n| n.parse::<u64>().ok())
                    .or_else(|| if is_200 { resp.content_length() } else { None });

                match resp.bytes().await {
                    Ok(b) if !b.is_empty() => {
                        return Ok((b.to_vec(), content_range_total, is_200));
                    }
                    Ok(_) => {
                        last_err = "Empty body returned by CDN".to_string();
                    }
                    Err(e) => {
                        last_err = format!("Body read failed: {e}");
                    }
                }
            }
            Ok(resp) => {
                let status = resp.status();
                if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::GONE {
                    got_403 = true;
                }
                last_err = format!("HTTP {status}");
            }
            Err(e) => {
                last_err = format!("HTTP send error: {e}");
            }
        }

        if attempt < 4 {
            let backoff_ms = 200 * (1u64 << attempt.min(3));
            tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
        }
    }

    let kind = if got_403 {
        io::ErrorKind::PermissionDenied
    } else {
        io::ErrorKind::ConnectionReset
    };
    Err(io::Error::new(kind, last_err))
}

impl Read for HttpRangeMediaSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Stream cancelled"));
        }
        let total_len = self.total_len();
        if total_len > 0 && self.pos >= total_len {
            return Ok(0);
        }

        let chunk_idx = self.pos / self.chunk_size;
        let offset = (self.pos % self.chunk_size) as usize;

        self.ensure_chunk(chunk_idx)?;
        // Keep the next 2 chunks (~64 seconds of audio) downloading asynchronously ahead of playback!
        self.schedule_prefetch_from(chunk_idx);

        let copied = {
            let st = self.store.0.lock();
            if let Some(chunk) = st.chunks.get(&chunk_idx) {
                if offset < chunk.len() {
                    let avail = chunk.len() - offset;
                    let to_copy = avail.min(buf.len());
                    buf[..to_copy].copy_from_slice(&chunk[offset..offset + to_copy]);
                    Some(to_copy)
                } else {
                    None
                }
            } else {
                None
            }
        };

        if let Some(n) = copied {
            self.pos += n as u64;
            return Ok(n);
        }

        // If we haven't reached total_len yet, drop any truncated chunk and re-fetch once
        let cur_total = self.total_len();
        if cur_total == 0 || self.pos < cur_total {
            {
                let mut st = self.store.0.lock();
                st.chunks.remove(&chunk_idx);
            }
            self.ensure_chunk(chunk_idx)?;
            let st = self.store.0.lock();
            if let Some(chunk) = st.chunks.get(&chunk_idx) {
                if offset < chunk.len() {
                    let avail = chunk.len() - offset;
                    let to_copy = avail.min(buf.len());
                    buf[..to_copy].copy_from_slice(&chunk[offset..offset + to_copy]);
                    self.pos += to_copy as u64;
                    return Ok(to_copy);
                }
            }
        }
        Ok(0)
    }
}

impl Seek for HttpRangeMediaSource {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let total_len = self.total_len();
        let new_pos: i64 = match pos {
            SeekFrom::Start(n) => n as i64,
            SeekFrom::Current(delta) => self.pos as i64 + delta,
            SeekFrom::End(delta) => total_len as i64 + delta,
        };
        if new_pos < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Seek before start of stream",
            ));
        }
        self.pos = new_pos as u64;
        // Proactively warm the target chunk on seek for snappy scrubbing
        let target_chunk = self.pos / self.chunk_size;
        self.spawn_chunk_fetch(target_chunk);
        Ok(self.pos)
    }
}

impl MediaSource for HttpRangeMediaSource {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        let len = self.total_len();
        if len > 0 {
            Some(len)
        } else {
            None
        }
    }
}
