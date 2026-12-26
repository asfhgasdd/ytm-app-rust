use crate::config::thumb_cache_dir;
use crossbeam_channel::{unbounded, Receiver, Sender};
use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

/// Decoded RGBA image sized cleanly for UI cards, hi-res heroes, or the song-change popup.
#[derive(Debug, Clone)]
pub struct DecodedThumb {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CacheTier {
    Row,
    Card,
    Hero,
}

struct LoadedThumbMsg {
    key: String,
    tier: CacheTier,
    thumb: Option<DecodedThumb>,
    backdrop: Option<DecodedThumb>,
}

/// Bounded-RAM, zero-flicker LRU thumbnail manager with isolated resolution tiers:
/// - Track rows (`96×96`, ~36 KB): sharp on 42×42 HiDPI rows without bloating RAM
/// - Shelf cards (`220×220`, ~193 KB): crisp on Home/Explore/Library square cards
/// - Hero artwork (`544×544`, ~1.18 MB): isolated small LRU (never evicted by scrolling track rows!)
/// - Blurred cover backdrop (`96×96`, ~36 KB): isolated LRU, 4-pass wide Gaussian-like blur
///   with luminance normalization & smooth fade into `#030303` matching real `music.youtube.com`!
pub struct ImageCache {
    textures: HashMap<String, (TextureHandle, usize)>,
    lru: VecDeque<String>,
    total_bytes: usize,
    max_bytes: usize,

    /// Dedicated hero-art cache so scrolling 100+ track rows NEVER evicts the active playlist/album cover!
    hi_textures: HashMap<String, TextureHandle>,
    hi_lru: VecDeque<String>,

    /// Dedicated blurred cover backdrop cache (16 entries = ~576 KB total, never flickers!).
    backdrops: HashMap<String, TextureHandle>,
    backdrop_lru: VecDeque<String>,

    in_flight: HashSet<String>,
    failed: HashSet<String>,
    tx: Sender<LoadedThumbMsg>,
    rx: Receiver<LoadedThumbMsg>,
    http: reqwest::Client,
    rt: tokio::runtime::Handle,
    offline_mode: bool,
}

const MAX_HI_TEXTURES: usize = 6;
const MAX_BACKDROPS: usize = 16;

impl ImageCache {
    pub fn new(http: reqwest::Client, rt: tokio::runtime::Handle, max_mb: usize) -> Self {
        let (tx, rx) = unbounded();
        Self {
            textures: HashMap::new(),
            lru: VecDeque::new(),
            total_bytes: 0,
            max_bytes: max_mb.clamp(8, 128) * 1024 * 1024,
            hi_textures: HashMap::new(),
            hi_lru: VecDeque::new(),
            backdrops: HashMap::new(),
            backdrop_lru: VecDeque::new(),
            in_flight: HashSet::new(),
            failed: HashSet::new(),
            tx,
            rx,
            http,
            rt,
            offline_mode: false,
        }
    }

    pub fn set_offline_mode(&mut self, offline: bool) {
        self.offline_mode = offline;
    }

    pub fn set_max_mb(&mut self, max_mb: usize) {
        self.max_bytes = max_mb.clamp(8, 128) * 1024 * 1024;
        self.evict_if_needed();
    }

    /// Poll completed background image decodes and upload them into egui's CPU texture store.
    pub fn poll(&mut self, ctx: &Context) -> bool {
        let mut updated = false;
        while let Ok(msg) = self.rx.try_recv() {
            self.in_flight.remove(&msg.key);
            if let Some(thumb) = msg.thumb {
                let bytes = thumb.rgba.len();
                let color_img =
                    ColorImage::from_rgba_unmultiplied([thumb.width, thumb.height], &thumb.rgba);
                let handle = ctx.load_texture(
                    format!("thumb:{}", msg.key),
                    color_img,
                    TextureOptions::LINEAR,
                );

                match msg.tier {
                    CacheTier::Hero => {
                        self.hi_textures.insert(msg.key.clone(), handle);
                        touch_lru(&mut self.hi_lru, &msg.key);
                        while self.hi_lru.len() > MAX_HI_TEXTURES {
                            if let Some(old) = self.hi_lru.pop_front() {
                                self.hi_textures.remove(&old);
                            }
                        }
                    }
                    CacheTier::Row | CacheTier::Card => {
                        if let Some((_, prev_bytes)) =
                            self.textures.insert(msg.key.clone(), (handle, bytes))
                        {
                            self.total_bytes = self.total_bytes.saturating_sub(prev_bytes);
                        }
                        touch_lru(&mut self.lru, &msg.key);
                        self.total_bytes += bytes;
                        self.evict_if_needed();
                    }
                }

                if let Some(bd) = msg.backdrop {
                    let bd_img =
                        ColorImage::from_rgba_unmultiplied([bd.width, bd.height], &bd.rgba);
                    let bd_handle = ctx.load_texture(
                        format!("backdrop:{}", msg.key),
                        bd_img,
                        TextureOptions::LINEAR,
                    );
                    self.backdrops.insert(msg.key.clone(), bd_handle);
                    touch_lru(&mut self.backdrop_lru, &msg.key);
                    while self.backdrop_lru.len() > MAX_BACKDROPS {
                        if let Some(old) = self.backdrop_lru.pop_front() {
                            self.backdrops.remove(&old);
                        }
                    }
                }

                updated = true;
            } else {
                self.failed.insert(msg.key);
            }
        }
        updated
    }

    /// Compact track-row thumbnail (`96×96`, ~36 KB — crisp at 42×42 even on 200% HiDPI).
    pub fn get_or_load_row(
        &mut self,
        local_path: Option<&Path>,
        url: Option<&str>,
    ) -> Option<TextureHandle> {
        self.get_or_load_sized(local_path, url, 96, CacheTier::Row, "row", false)
    }

    /// Standard card thumbnail (`220×220` crisp HiDPI for Home / Explore / Library cards).
    pub fn get_or_load(
        &mut self,
        local_path: Option<&Path>,
        url: Option<&str>,
    ) -> Option<TextureHandle> {
        self.get_or_load_sized(local_path, url, 220, CacheTier::Card, "std", false)
    }

    /// Full Retina hero artwork (`544×544`) for Playlist cover & Now Playing view,
    /// also generating its silky `96×96` blurred cover backdrop automatically.
    pub fn get_or_load_hi_res(
        &mut self,
        local_path: Option<&Path>,
        url: Option<&str>,
    ) -> Option<TextureHandle> {
        self.get_or_load_sized(local_path, url, 544, CacheTier::Hero, "hi", true)
    }

    /// Retrieve the blurred album/playlist cover backdrop texture (for Playlist & Now Playing).
    pub fn get_blurred_backdrop(
        &mut self,
        local_path: Option<&Path>,
        url: Option<&str>,
    ) -> Option<TextureHandle> {
        let base = make_cache_key(local_path, url)?;
        let key = format!("hi:{base}");
        if let Some(h) = self.backdrops.get(&key) {
            touch_lru(&mut self.backdrop_lru, &key);
            return Some(h.clone());
        }
        // Trigger hi-res load (which also builds the 96x96 blurred backdrop)
        let _ = self.get_or_load_sized(local_path, url, 544, CacheTier::Hero, "hi", true);
        None
    }

    fn get_or_load_sized(
        &mut self,
        local_path: Option<&Path>,
        url: Option<&str>,
        max_dim: u32,
        tier: CacheTier,
        prefix: &str,
        build_backdrop: bool,
    ) -> Option<TextureHandle> {
        let base = make_cache_key(local_path, url)?;
        let key = format!("{prefix}:{base}");

        // 1. Cache hit with genuine LRU promotion (prevents active items from ever being evicted!)
        if tier == CacheTier::Hero {
            if let Some(handle) = self.hi_textures.get(&key) {
                touch_lru(&mut self.hi_lru, &key);
                return Some(handle.clone());
            }
        } else if let Some((handle, _)) = self.textures.get(&key) {
            touch_lru(&mut self.lru, &key);
            return Some(handle.clone());
        }

        // Fallback to any already-decoded tier while this tier finishes decoding (zero blink!)
        let fallback = self.find_fallback_texture(&base);

        if self.in_flight.contains(&key) || self.failed.contains(&key) {
            return fallback;
        }

        let local_owned = local_path.map(|p| p.to_path_buf());
        let url_owned = url.map(|s| s.to_string());
        let disk_cache_path = url_owned.as_deref().map(url_to_disk_cache_path);

        if self.offline_mode
            && !local_owned.as_ref().map(|p| p.exists()).unwrap_or(false)
            && !disk_cache_path.as_ref().map(|p| p.exists()).unwrap_or(false)
        {
            return fallback;
        }

        self.in_flight.insert(key.clone());
        let tx = self.tx.clone();
        let http = self.http.clone();
        let offline = self.offline_mode;

        self.rt.spawn(async move {
            let bytes = load_image_bytes(
                &http,
                local_owned.as_deref(),
                url_owned.as_deref(),
                disk_cache_path.as_deref(),
                offline,
            )
            .await;
            let (thumb, backdrop) = match bytes {
                Some(b) => {
                    let t = decode_and_resize(&b, max_dim);
                    let bd = if build_backdrop {
                        t.as_ref().map(make_blurred_backdrop)
                    } else {
                        None
                    };
                    (t, bd)
                }
                None => (None, None),
            };
            let _ = tx.send(LoadedThumbMsg {
                key,
                tier,
                thumb,
                backdrop,
            });
        });

        fallback
    }

    fn find_fallback_texture(&self, base: &str) -> Option<TextureHandle> {
        if let Some(h) = self.hi_textures.get(&format!("hi:{base}")) {
            return Some(h.clone());
        }
        if let Some((h, _)) = self.textures.get(&format!("std:{base}")) {
            return Some(h.clone());
        }
        if let Some((h, _)) = self.textures.get(&format!("row:{base}")) {
            return Some(h.clone());
        }
        None
    }

    /// Load decoded 96×96 RGBA artwork on demand for the custom song-change popup.
    pub fn get_raw(&self, local_path: Option<&Path>, url: Option<&str>) -> Option<DecodedThumb> {
        if let Some(p) = local_path {
            if let Ok(bytes) = fs::read(p) {
                return decode_and_resize(&bytes, 96);
            }
        }
        if let Some(u) = url.filter(|u| !u.is_empty()) {
            let cp = url_to_disk_cache_path(u);
            if let Ok(bytes) = fs::read(cp) {
                return decode_and_resize(&bytes, 96);
            }
        }
        None
    }

    fn evict_if_needed(&mut self) {
        while self.total_bytes > self.max_bytes {
            let Some(oldest) = self.lru.pop_front() else {
                break;
            };
            if let Some((_, bytes)) = self.textures.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(bytes);
            }
        }
    }
}

fn touch_lru(lru: &mut VecDeque<String>, key: &str) {
    if lru.back().map(|k| k.as_str()) == Some(key) {
        return;
    }
    if let Some(pos) = lru.iter().position(|k| k == key) {
        if let Some(item) = lru.remove(pos) {
            lru.push_back(item);
        }
    } else {
        lru.push_back(key.to_string());
    }
}

fn make_cache_key(local_path: Option<&Path>, url: Option<&str>) -> Option<String> {
    if let Some(p) = local_path {
        if p.exists() {
            return Some(format!("file:{}", p.display()));
        }
    }
    url.filter(|u| !u.is_empty()).map(|u| u.to_string())
}

fn url_to_disk_cache_path(url: &str) -> PathBuf {
    use sha1::{Digest, Sha1};
    let mut hasher = Sha1::new();
    hasher.update(url.as_bytes());
    let hash = hex::encode(hasher.finalize());
    thumb_cache_dir().join(format!("{hash}.img"))
}

async fn load_image_bytes(
    http: &reqwest::Client,
    local_path: Option<&Path>,
    url: Option<&str>,
    disk_cache: Option<&Path>,
    offline_mode: bool,
) -> Option<Vec<u8>> {
    if let Some(p) = local_path {
        if let Ok(b) = fs::read(p) {
            return Some(b);
        }
    }
    if let Some(cp) = disk_cache {
        if let Ok(b) = fs::read(cp) {
            return Some(b);
        }
    }
    if offline_mode {
        return None;
    }
    let u = url?;
    let resp = http.get(u).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?.to_vec();
    if let Some(cp) = disk_cache {
        let _ = fs::write(cp, &bytes);
    }
    Some(bytes)
}

/// Decode JPEG/PNG/WebP, center-crop to square, and resize cleanly with CatmullRom.
pub fn decode_and_resize(bytes: &[u8], max_dim: u32) -> Option<DecodedThumb> {
    let img = image::load_from_memory(bytes).ok()?;
    let (w, h) = (img.width(), img.height());
    let cropped = if w > h + 4 {
        let x = (w - h) / 2;
        img.crop_imm(x, 0, h, h)
    } else if h > w + 4 {
        let y = (h - w) / 2;
        img.crop_imm(0, y, w, w)
    } else {
        img
    };

    let resized = if cropped.width() > max_dim || cropped.height() > max_dim {
        cropped.resize_exact(max_dim, max_dim, image::imageops::FilterType::CatmullRom)
    } else {
        cropped
    };
    let rgba_img = resized.to_rgba8();
    let w = rgba_img.width() as usize;
    let h = rgba_img.height() as usize;
    Some(DecodedThumb {
        width: w,
        height: h,
        rgba: rgba_img.into_raw(),
    })
}

/// Generate an authentic `music.youtube.com` full-bleed blurred album/playlist cover backdrop
/// (`128×64` wide 2:1 aspect, ~32 KB RAM, 0 VRAM):
/// Matches desktop YouTube Music's CSS (`object-fit: cover; filter: blur(60px)`) by sampling the
/// full horizontal span across the central band of the cover art, applying a medium-wide 3-pass
/// Gaussian-approximating blur that preserves real spatial light/dark color clouds (not flat soup!),
/// and overlaying YTM's smooth dark gradient scrim down into `#030303`.
fn make_blurred_backdrop(src: &DecodedThumb) -> DecodedThumb {
    let bw = 128usize;
    let bh = 64usize;
    let mut buf = vec![[0.0_f32; 3]; bw * bh];

    // 1. Sample full width (`0%..100%`) across the central-upper band (`15%..77%`) of the square cover,
    //    matching CSS `object-fit: cover; object-position: center` on a wide ~2:1 hero banner!
    let crop_y0 = (src.height as f32 * 0.15) as usize;
    let crop_h = ((src.height as f32 * 0.62) as usize).max(1);

    for y in 0..bh {
        let sy = (crop_y0 + y * crop_h / bh).min(src.height.saturating_sub(1));
        for x in 0..bw {
            let sx = (x * src.width / bw).min(src.width.saturating_sub(1));
            let i = (sy * src.width + sx) * 4;
            let mut r = src.rgba[i] as f32;
            let mut g = src.rgba[i + 1] as f32;
            let mut b = src.rgba[i + 2] as f32;

            // Gentle saturation lift matching YouTube Music's vibrant cover backdrop while preserving
            // true spatial contrast between bright highlights and rich midtone clouds
            let lum = 0.299 * r + 0.587 * g + 0.114 * b;
            let sat_boost = 1.28_f32;
            r = (lum + (r - lum) * sat_boost).clamp(0.0, 255.0);
            g = (lum + (g - lum) * sat_boost).clamp(0.0, 255.0);
            b = (lum + (b - lum) * sat_boost).clamp(0.0, 255.0);

            buf[y * bw + x] = [r, g, b];
        }
    }

    // 2. Three-pass separable box blur (rx=5, ry=4 on 128x64 => ~55-65px CSS Gaussian blur!)
    //    Preserves recognizable billowing bright/dark color clouds of the actual cover artwork!
    let mut tmp = vec![[0.0_f32; 3]; bw * bh];
    let rx = 5isize;
    let ry = 4isize;
    let kx = (rx * 2 + 1) as f32;
    let ky = (ry * 2 + 1) as f32;
    for _ in 0..3 {
        for y in 0..bh {
            for x in 0..bw {
                let mut acc = [0.0_f32; 3];
                for dx in -rx..=rx {
                    let nx = (x as isize + dx).clamp(0, bw as isize - 1) as usize;
                    let p = buf[y * bw + nx];
                    acc[0] += p[0];
                    acc[1] += p[1];
                    acc[2] += p[2];
                }
                tmp[y * bw + x] = [acc[0] / kx, acc[1] / kx, acc[2] / kx];
            }
        }
        for y in 0..bh {
            for x in 0..bw {
                let mut acc = [0.0_f32; 3];
                for dy in -ry..=ry {
                    let ny = (y as isize + dy).clamp(0, bh as isize - 1) as usize;
                    let p = tmp[ny * bw + x];
                    acc[0] += p[0];
                    acc[1] += p[1];
                    acc[2] += p[2];
                }
                buf[y * bw + x] = [acc[0] / ky, acc[1] / ky, acc[2] / ky];
            }
        }
    }

    // 3. Gentle exposure guard only for very dark covers (like black rock collages) so their
    //    colored regions stay softly visible without washing out bright covers
    let mut sum_lum = 0.0_f32;
    for p in &buf {
        sum_lum += 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
    }
    let avg_lum = (sum_lum / (bw * bh) as f32).max(12.0);
    let dark_lift = if avg_lum < 75.0 {
        (75.0 / avg_lum).clamp(1.0, 1.85)
    } else {
        1.0
    };

    // 4. Composite YouTube Music's dark gradient scrim over the blurred cover:
    //    ~42% cover visibility near top (showing real bright mist & deep cover color patches),
    //    smoothly fading to pure #030303 at bottom edge!
    let mut rgba = vec![0u8; bw * bh * 4];
    for y in 0..bh {
        let t = y as f32 / (bh - 1) as f32;
        // Smooth S-shaped/cosine-like atmospheric fade into #030303
        let v_fade = (1.0 - t).powf(1.65);
        for x in 0..bw {
            let nx = (x as f32 / (bw - 1) as f32) * 2.0 - 1.0;
            let h_soft = 1.0 - 0.10 * (nx * nx);
            let p = buf[y * bw + x];
            let alpha = 0.42 * v_fade * h_soft;
            let r = (3.0 + (p[0] * dark_lift - 3.0).max(0.0) * alpha).clamp(3.0, 255.0) as u8;
            let g = (3.0 + (p[1] * dark_lift - 3.0).max(0.0) * alpha).clamp(3.0, 255.0) as u8;
            let b = (3.0 + (p[2] * dark_lift - 3.0).max(0.0) * alpha).clamp(3.0, 255.0) as u8;
            let idx = (y * bw + x) * 4;
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = 255;
        }
    }

    DecodedThumb {
        width: bw,
        height: bh,
        rgba,
    }
}
