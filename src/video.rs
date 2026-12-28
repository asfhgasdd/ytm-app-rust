use crate::audio::stream_source::HttpRangeMediaSource;
use crate::model::{ResolvedVideoStream, VideoCodec};
use crossbeam_channel::{unbounded, Receiver, Sender};
use egui::{Color32, ColorImage, Context, TextureHandle, TextureOptions};
use parking_lot::Mutex;
use rusty_h264_common::YuvFrame;
use rusty_h264_decoder::Decoder as H264Decoder;
use std::collections::{BTreeMap, VecDeque};
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase};

#[derive(Debug, Clone)]
pub struct ActiveVideoInfo {
    pub width: u32,
    pub height: u32,
    #[allow(dead_code)]
    pub fps: u32,
    pub badge: String,
    pub codec: &'static str,
    pub is_gpu: bool,
}

enum VideoCmd {
    Start {
        generation: u64,
        candidates: Vec<ResolvedVideoStream>,
        start_pos_ms: u64,
    },
    Stop {
        generation: u64,
    },
    Shutdown,
}

struct PendingFrame {
    image: ColorImage,
    frame_seq: u64,
}

/// Audio-clock-synchronized music video player supporting up to **4K (2160p60)** across
/// **AV1, VP9, and H.264**.
///
/// On Windows, lazily creates a D3D11 DXVA Media Foundation GPU decoder ONLY while a video
/// is actively playing, and drops all GPU resources immediately when stopped (`Song` mode
/// or overlay closed) so VRAM returns to **0 MB**! Falls back automatically to pure-Rust
/// `rusty_h264-decoder` on CPU if needed.
pub struct VideoEngine {
    cmd_tx: Sender<VideoCmd>,
    generation: Arc<AtomicU64>,
    cancel_current: Arc<Mutex<Arc<AtomicBool>>>,
    audio_pos_ms: Arc<AtomicU64>,
    audio_playing: Arc<AtomicBool>,
    target_max_w: Arc<AtomicU32>,
    latest_frame: Arc<Mutex<Option<PendingFrame>>>,
    active_info: Arc<Mutex<Option<ActiveVideoInfo>>>,
    active: Arc<AtomicBool>,
    texture: Option<TextureHandle>,
    uploaded_seq: u64,
    _worker: Option<thread::JoinHandle<()>>,
}

impl VideoEngine {
    pub fn new(http: reqwest::Client, rt: tokio::runtime::Handle) -> Self {
        let (cmd_tx, cmd_rx) = unbounded::<VideoCmd>();
        let generation = Arc::new(AtomicU64::new(0));
        let cancel_current = Arc::new(Mutex::new(Arc::new(AtomicBool::new(false))));
        let audio_pos_ms = Arc::new(AtomicU64::new(0));
        let audio_playing = Arc::new(AtomicBool::new(false));
        let target_max_w = Arc::new(AtomicU32::new(1920));
        let latest_frame = Arc::new(Mutex::new(None));
        let active_info = Arc::new(Mutex::new(None));
        let active = Arc::new(AtomicBool::new(false));

        let g = Arc::clone(&generation);
        let c = Arc::clone(&cancel_current);
        let pos = Arc::clone(&audio_pos_ms);
        let play = Arc::clone(&audio_playing);
        let tw = Arc::clone(&target_max_w);
        let lf = Arc::clone(&latest_frame);
        let info = Arc::clone(&active_info);
        let act = Arc::clone(&active);

        let worker = thread::Builder::new()
            .name("ytm-video-engine".into())
            .spawn(move || {
                video_worker_loop(cmd_rx, http, rt, g, c, pos, play, tw, lf, info, act);
            })
            .expect("Failed spawning video thread");

        Self {
            cmd_tx,
            generation,
            cancel_current,
            audio_pos_ms,
            audio_playing,
            target_max_w,
            latest_frame,
            active_info,
            active,
            texture: None,
            uploaded_seq: 0,
            _worker: Some(worker),
        }
    }

    pub fn sync_audio_clock(&self, pos_ms: u64, is_playing: bool) {
        self.audio_pos_ms.store(pos_ms, Ordering::Relaxed);
        self.audio_playing.store(is_playing, Ordering::Relaxed);
    }

    /// Update the target output width cap (e.g. `1280` in windowed Now Playing,
    /// or full physical monitor width up to `3840` in fullscreen).
    pub fn set_target_max_width(&self, max_w: u32) {
        self.target_max_w.store(max_w.clamp(640, 3840), Ordering::Relaxed);
    }

    pub fn start(&mut self, candidates: Vec<ResolvedVideoStream>, start_pos_ms: u64) -> u64 {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut cancel = self.cancel_current.lock();
            cancel.store(true, Ordering::SeqCst);
            *cancel = Arc::new(AtomicBool::new(false));
        }
        *self.latest_frame.lock() = None;
        *self.active_info.lock() = None;
        self.texture = None;
        self.uploaded_seq = 0;
        self.active.store(true, Ordering::SeqCst);
        let _ = self.cmd_tx.send(VideoCmd::Start {
            generation: gen,
            candidates,
            start_pos_ms,
        });
        gen
    }

    pub fn stop(&mut self) {
        let stop_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.cancel_current.lock().store(true, Ordering::SeqCst);
        self.active.store(false, Ordering::SeqCst);
        *self.latest_frame.lock() = None;
        *self.active_info.lock() = None;
        self.texture = None;
        self.uploaded_seq = 0;
        let _ = self.cmd_tx.send(VideoCmd::Stop { generation: stop_gen });
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    pub fn active_info(&self) -> Option<ActiveVideoInfo> {
        self.active_info.lock().clone()
    }

    /// Upload the latest decoded RGBA frame into the single reused `egui::TextureHandle`.
    /// Returns `true` if a new video frame arrived (so the UI schedules a repaint).
    pub fn poll_texture(&mut self, ctx: &Context) -> bool {
        let pending = {
            let mut guard = self.latest_frame.lock();
            match guard.as_ref() {
                Some(f) if f.frame_seq != self.uploaded_seq => guard.take(),
                _ => None,
            }
        };
        if let Some(frame) = pending {
            self.uploaded_seq = frame.frame_seq;
            if let Some(ref mut tex) = self.texture {
                tex.set(frame.image, TextureOptions::LINEAR);
            } else {
                self.texture = Some(ctx.load_texture(
                    "ytm_active_video_frame",
                    frame.image,
                    TextureOptions::LINEAR,
                ));
            }
            return true;
        }
        false
    }

    pub fn current_texture(&self) -> Option<&TextureHandle> {
        self.texture.as_ref()
    }
}

impl Drop for VideoEngine {
    fn drop(&mut self) {
        self.cancel_current.lock().store(true, Ordering::SeqCst);
        let _ = self.cmd_tx.send(VideoCmd::Shutdown);
    }
}

enum ActiveBackend {
    #[cfg(windows)]
    Gpu {
        generation: u64,
        decoder: crate::video_mf::MfGpuDecoder,
        queued_frame: Option<crate::video_mf::MfDecodedFrame>,
        last_pts_ms: u64,
        frame_seq: u64,
    },
    Cpu(ActiveCpuVideo),
}

impl ActiveBackend {
    fn generation(&self) -> u64 {
        match self {
            #[cfg(windows)]
            ActiveBackend::Gpu { generation, .. } => *generation,
            ActiveBackend::Cpu(v) => v.generation,
        }
    }

    fn last_pts_ms(&self) -> u64 {
        match self {
            #[cfg(windows)]
            ActiveBackend::Gpu { last_pts_ms, .. } => *last_pts_ms,
            ActiveBackend::Cpu(v) => v.last_pts_ms,
        }
    }
}

struct ActiveCpuVideo {
    generation: u64,
    format: Box<dyn FormatReader>,
    track_id: u32,
    time_base: TimeBase,
    nal_len_size: usize,
    sps_pps_annex_b: Vec<u8>,
    decoder: H264Decoder,
    annex_buf: Vec<u8>,
    reorder: BTreeMap<(u64, i32), YuvFrame>,
    pts_queue: VecDeque<u64>,
    gop_id: u64,
    last_pts_ms: u64,
    frame_seq: u64,
    eof: bool,
}

#[allow(clippy::too_many_arguments)]
fn video_worker_loop(
    cmd_rx: Receiver<VideoCmd>,
    http: reqwest::Client,
    rt: tokio::runtime::Handle,
    generation: Arc<AtomicU64>,
    cancel_current: Arc<Mutex<Arc<AtomicBool>>>,
    audio_pos_ms: Arc<AtomicU64>,
    audio_playing: Arc<AtomicBool>,
    target_max_w: Arc<AtomicU32>,
    latest_frame: Arc<Mutex<Option<PendingFrame>>>,
    active_info: Arc<Mutex<Option<ActiveVideoInfo>>>,
    active_flag: Arc<AtomicBool>,
) {
    let mut active: Option<ActiveBackend> = None;
    let mut last_seek_at = Instant::now() - Duration::from_secs(5);
    let mut last_published_at = Instant::now();

    loop {
        let cmd_opt = if active.is_none() {
            match cmd_rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        } else {
            cmd_rx.try_recv().ok()
        };

        if let Some(cmd) = cmd_opt {
            match cmd {
                VideoCmd::Shutdown => break,
                VideoCmd::Stop { generation: stop_gen } => {
                    // Dropping `active` releases D3D11 + Media Foundation -> 0 MB VRAM!
                    active = None;
                    *active_info.lock() = None;
                    if stop_gen == generation.load(Ordering::SeqCst) {
                        active_flag.store(false, Ordering::SeqCst);
                    }
                    continue;
                }
                VideoCmd::Start {
                    generation: gen,
                    candidates,
                    start_pos_ms,
                } => {
                    if gen != generation.load(Ordering::SeqCst) {
                        continue;
                    }
                    active = None;
                    let cancel = Arc::clone(&cancel_current.lock());
                    let max_w = target_max_w.load(Ordering::Relaxed);
                    match open_best_backend(
                        gen,
                        &candidates,
                        &http,
                        &rt,
                        cancel,
                        start_pos_ms,
                        max_w,
                        &generation,
                    ) {
                        Ok((mut backend, info)) => {
                            if gen != generation.load(Ordering::SeqCst) {
                                continue;
                            }
                            *active_info.lock() = Some(info);
                            // Publish frame #1 immediately so paused/starting video shows crisp HD right away
                            publish_initial_frame(&mut backend, max_w, &latest_frame);
                            active = Some(backend);
                        }
                        Err(e) => {
                            log::warn!("Video decoder open failed: {e}");
                            *active_info.lock() = None;
                            active_flag.store(false, Ordering::SeqCst);
                        }
                    }
                    continue;
                }
            }
        }

        let Some(ref mut backend) = active else {
            continue;
        };
        if backend.generation() != generation.load(Ordering::SeqCst) {
            active = None;
            continue;
        }

        let cur_audio_ms = audio_pos_ms.load(Ordering::Relaxed);
        let is_playing = audio_playing.load(Ordering::Relaxed);
        let max_w = target_max_w.load(Ordering::Relaxed);

        if !is_playing {
            let drift = cur_audio_ms.abs_diff(backend.last_pts_ms());
            if drift > 1_000 && last_seek_at.elapsed() >= Duration::from_millis(350) {
                last_seek_at = Instant::now();
                if seek_backend(backend, cur_audio_ms) {
                    publish_initial_frame(backend, max_w, &latest_frame);
                }
            } else {
                thread::sleep(Duration::from_millis(25));
            }
            continue;
        }

        // YouTube DASH GOPs are ~5.12s: only trigger a forward seek on a genuine >6.5s user jump
        // (with a 2.5s cooldown) so seeking to a 5s keyframe NEVER traps the decoder in an infinite
        // seek-to-keyframe freeze loop while audio continues!
        let backward_seek = cur_audio_ms + 300 < backend.last_pts_ms();
        let forward_jump = cur_audio_ms > backend.last_pts_ms() + 6_500;
        if (backward_seek && last_seek_at.elapsed() >= Duration::from_millis(350))
            || (forward_jump && last_seek_at.elapsed() >= Duration::from_millis(2_500))
        {
            last_seek_at = Instant::now();
            let _ = seek_backend(backend, cur_audio_ms);
        }

        match backend {
            #[cfg(windows)]
            ActiveBackend::Gpu {
                decoder,
                queued_frame,
                last_pts_ms,
                frame_seq,
                ..
            } => {
                if queued_frame.is_none() && !decoder.eof {
                    match decoder.read_next_frame(max_w) {
                        Ok(Some(f)) => *queued_frame = Some(f),
                        Ok(None) => {
                            thread::sleep(Duration::from_millis(20));
                            continue;
                        }
                        Err(e) => {
                            log::warn!("GPU video read error: {e}");
                            thread::sleep(Duration::from_millis(25));
                            continue;
                        }
                    }
                }
                let Some(ref f) = queued_frame else {
                    thread::sleep(Duration::from_millis(20));
                    continue;
                };
                let now_audio_ms = audio_pos_ms.load(Ordering::Relaxed);
                if f.pts_ms > now_audio_ms + 8 {
                    let wait_ms = (f.pts_ms - now_audio_ms).min(10);
                    thread::sleep(Duration::from_millis(wait_ms));
                    continue;
                }
                let frame = queued_frame.take().unwrap();
                *last_pts_ms = frame.pts_ms;
                // If we fell slightly behind (>90ms), skip uploading this frame to catch up,
                // but ALWAYS publish at least every 140ms so video never appears frozen!
                if now_audio_ms > frame.pts_ms + 90
                    && !decoder.eof
                    && last_published_at.elapsed() < Duration::from_millis(140)
                {
                    continue;
                }
                last_published_at = Instant::now();
                *frame_seq += 1;
                *latest_frame.lock() = Some(PendingFrame {
                    image: frame.image,
                    frame_seq: *frame_seq,
                });
            }
            ActiveBackend::Cpu(v) => {
                while v.reorder.len() < 8 && !v.eof {
                    if !decode_one_video_packet(v) {
                        break;
                    }
                    if v.generation != generation.load(Ordering::SeqCst) {
                        break;
                    }
                }
                let Some(&pts_ms) = v.pts_queue.front() else {
                    if v.eof {
                        thread::sleep(Duration::from_millis(20));
                    }
                    continue;
                };
                let now_audio_ms = audio_pos_ms.load(Ordering::Relaxed);
                if pts_ms > now_audio_ms + 8 {
                    let wait_ms = (pts_ms - now_audio_ms).min(12);
                    thread::sleep(Duration::from_millis(wait_ms));
                    continue;
                }
                if let Some((pts, frame)) = pop_ready_frame(v, v.eof) {
                    v.last_pts_ms = pts;
                    if now_audio_ms > pts + 70 && !v.reorder.is_empty() {
                        v.decoder.recycle_frame(frame);
                    } else {
                        publish_cpu_frame(v, frame, &latest_frame);
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn open_best_backend(
    generation: u64,
    candidates: &[ResolvedVideoStream],
    http: &reqwest::Client,
    rt: &tokio::runtime::Handle,
    cancel: Arc<AtomicBool>,
    start_pos_ms: u64,
    max_out_w: u32,
    gen_atomic: &Arc<AtomicU64>,
) -> Result<(ActiveBackend, ActiveVideoInfo), String> {
    let mut last_err = "No video streams to open".to_string();

    // 1. Try Windows GPU hardware decoder (Media Foundation + D3D11 DXVA) across candidates
    //    starting from the highest resolution (4K 2160p -> 1440p -> 1080p -> 720p).
    #[cfg(windows)]
    {
        for stream in candidates {
            if generation != gen_atomic.load(Ordering::SeqCst) {
                return Err("Cancelled".to_string());
            }
            match crate::video_mf::MfGpuDecoder::open(stream, http, rt, Arc::clone(&cancel), start_pos_ms) {
                Ok(mut dec) => {
                    // Verify the GPU decoder actually yields frame #1 before committing to this codec
                    // (e.g. if AV1/VP9 extension isn't present on a user's machine, fall through cleanly!)
                    match dec.read_next_frame(max_out_w) {
                        Ok(Some(first_frame)) => {
                            let info = ActiveVideoInfo {
                                width: dec.width.max(stream.width),
                                height: dec.height.max(stream.height),
                                fps: stream.fps,
                                badge: stream.resolution_badge(),
                                codec: stream.codec.label(),
                                is_gpu: true,
                            };
                            let pts = first_frame.pts_ms;
                            return Ok((
                                ActiveBackend::Gpu {
                                    generation,
                                    decoder: dec,
                                    queued_frame: Some(first_frame),
                                    last_pts_ms: pts,
                                    frame_seq: 0,
                                },
                                info,
                            ));
                        }
                        Ok(None) => {
                            last_err = format!(
                                "GPU MF returned empty stream for {}x{} {}",
                                stream.width,
                                stream.height,
                                stream.codec.label()
                            );
                        }
                        Err(e) => {
                            last_err = format!(
                                "GPU MF {} {}p failed: {e}",
                                stream.codec.label(),
                                stream.height
                            );
                        }
                    }
                }
                Err(e) => {
                    log::warn!("GPU MF open {} {}p failed: {e}", stream.codec.label(), stream.height);
                    last_err = format!(
                        "GPU MF open {} {}p failed: {e}",
                        stream.codec.label(),
                        stream.height
                    );
                }
            }
        }
    }

    // 2. Pure-Rust CPU H.264 fallback (zero VRAM, guaranteed to work on any machine)
    for stream in candidates.iter().filter(|s| s.codec == VideoCodec::H264) {
        if generation != gen_atomic.load(Ordering::SeqCst) {
            return Err("Cancelled".to_string());
        }
        match open_cpu_h264_decoder(generation, stream, http, rt, Arc::clone(&cancel), start_pos_ms)
        {
            Ok(cpu) => {
                let info = ActiveVideoInfo {
                    width: stream.width,
                    height: stream.height,
                    fps: stream.fps,
                    badge: stream.resolution_badge(),
                    codec: "H.264",
                    is_gpu: false,
                };
                return Ok((ActiveBackend::Cpu(cpu), info));
            }
            Err(e) => last_err = e,
        }
    }

    Err(last_err)
}

fn publish_initial_frame(
    backend: &mut ActiveBackend,
    max_w: u32,
    latest_frame: &Arc<Mutex<Option<PendingFrame>>>,
) {
    match backend {
        #[cfg(windows)]
        ActiveBackend::Gpu {
            decoder,
            queued_frame,
            last_pts_ms,
            frame_seq,
            ..
        } => {
            let frame_opt = queued_frame
                .take()
                .or_else(|| decoder.read_next_frame(max_w).ok().flatten());
            if let Some(frame) = frame_opt {
                *last_pts_ms = frame.pts_ms;
                *frame_seq += 1;
                *latest_frame.lock() = Some(PendingFrame {
                    image: frame.image,
                    frame_seq: *frame_seq,
                });
            }
        }
        ActiveBackend::Cpu(v) => {
            for _ in 0..10 {
                if !decode_one_video_packet(v) {
                    break;
                }
                if let Some((pts, frame)) = pop_ready_frame(v, false) {
                    v.last_pts_ms = pts;
                    publish_cpu_frame(v, frame, latest_frame);
                    break;
                }
            }
        }
    }
}

fn seek_backend(backend: &mut ActiveBackend, target_ms: u64) -> bool {
    match backend {
        #[cfg(windows)]
        ActiveBackend::Gpu {
            decoder,
            queued_frame,
            last_pts_ms,
            ..
        } => {
            let ok = decoder.seek(target_ms);
            if ok {
                *queued_frame = None;
                *last_pts_ms = target_ms;
            }
            ok
        }
        ActiveBackend::Cpu(v) => seek_cpu_video(v, target_ms),
    }
}

fn open_cpu_h264_decoder(
    generation: u64,
    stream: &ResolvedVideoStream,
    http: &reqwest::Client,
    rt: &tokio::runtime::Handle,
    cancel: Arc<AtomicBool>,
    start_pos_ms: u64,
) -> Result<ActiveCpuVideo, String> {
    let src = HttpRangeMediaSource::open(
        http.clone(),
        rt.clone(),
        stream.url.clone(),
        stream.user_agent.clone(),
        stream.content_length,
        cancel,
    )?;

    let mut hint = Hint::new();
    hint.with_extension("mp4");
    let mss = MediaSourceStream::new(Box::new(src), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("Video MP4 probe failed: {e}"))?;

    let track = format
        .default_track(TrackType::Video)
        .ok_or_else(|| "No video track in MP4 stream".to_string())?;

    let track_id = track.id;
    let time_base = track.time_base.unwrap_or_else(|| {
        TimeBase::new(NonZeroU32::new(1).unwrap(), NonZeroU32::new(90_000).unwrap())
    });
    let extra_data = match track.codec_params.as_ref() {
        Some(CodecParameters::Video(vp)) => vp
            .extra_data
            .iter()
            .find(|e| e.data.first() == Some(&1))
            .or_else(|| vp.extra_data.first())
            .map(|e| e.data.as_ref())
            .unwrap_or(&[]),
        _ => return Err("Missing video codec parameters".to_string()),
    };

    let (nal_len_size, sps_pps_annex_b) = parse_avcc_to_annex_b(extra_data)
        .ok_or_else(|| "Invalid or missing H.264 avcC configuration".to_string())?;

    let mut decoder = H264Decoder::new();
    let _ = decoder.decode(&sps_pps_annex_b);

    if start_pos_ms > 500 {
        let _ = format.seek(
            SeekMode::Coarse,
            SeekTo::Time {
                time: Time::from_millis_u64(start_pos_ms),
                track_id: Some(track_id),
            },
        );
    }

    Ok(ActiveCpuVideo {
        generation,
        format,
        track_id,
        time_base,
        nal_len_size,
        sps_pps_annex_b,
        decoder,
        annex_buf: Vec::with_capacity(128 * 1024),
        reorder: BTreeMap::new(),
        pts_queue: VecDeque::with_capacity(16),
        gop_id: 0,
        last_pts_ms: start_pos_ms,
        frame_seq: 0,
        eof: false,
    })
}

fn seek_cpu_video(v: &mut ActiveCpuVideo, target_ms: u64) -> bool {
    let ok = v
        .format
        .seek(
            SeekMode::Coarse,
            SeekTo::Time {
                time: Time::from_millis_u64(target_ms),
                track_id: Some(v.track_id),
            },
        )
        .is_ok();
    if ok {
        v.decoder = H264Decoder::new();
        let _ = v.decoder.decode(&v.sps_pps_annex_b);
        v.reorder.clear();
        v.pts_queue.clear();
        v.gop_id += 1;
        v.last_pts_ms = target_ms;
        v.eof = false;
    }
    ok
}

fn decode_one_video_packet(v: &mut ActiveCpuVideo) -> bool {
    loop {
        match v.format.next_packet() {
            Ok(Some(pkt)) => {
                if pkt.track_id != v.track_id {
                    continue;
                }
                let pts_ms = v
                    .time_base
                    .calc_time(pkt.pts)
                    .map(|t| t.as_millis().max(0) as u64)
                    .unwrap_or(v.last_pts_ms);

                let is_idr = avcc_packet_to_annex_b(&pkt.data, v.nal_len_size, &mut v.annex_buf);
                if v.annex_buf.is_empty() {
                    continue;
                }
                if is_idr && !v.reorder.is_empty() {
                    v.gop_id += 1;
                }
                if let Ok(Some(frame)) = v.decoder.decode(&v.annex_buf) {
                    let poc = v.decoder.last_poc();
                    v.reorder.insert((v.gop_id, poc), frame);
                    let mono_pts = v
                        .pts_queue
                        .back()
                        .copied()
                        .map(|prev| pts_ms.max(prev + 1))
                        .unwrap_or(pts_ms);
                    v.pts_queue.push_back(mono_pts);
                    return true;
                }
            }
            Ok(None) => {
                v.eof = true;
                if let Some(frame) = v.decoder.flush() {
                    let poc = v.decoder.last_poc();
                    v.reorder.insert((v.gop_id, poc), frame);
                    let next_pts = v
                        .pts_queue
                        .back()
                        .copied()
                        .unwrap_or(v.last_pts_ms)
                        .saturating_add(33);
                    v.pts_queue.push_back(next_pts);
                    return true;
                }
                return false;
            }
            Err(_) => {
                v.eof = true;
                return false;
            }
        }
    }
}

fn pop_ready_frame(v: &mut ActiveCpuVideo, _force_drain: bool) -> Option<(u64, YuvFrame)> {
    let key = *v.reorder.keys().next()?;
    let frame = v.reorder.remove(&key)?;
    let pts = v.pts_queue.pop_front().unwrap_or(v.last_pts_ms);
    Some((pts, frame))
}

fn publish_cpu_frame(
    v: &mut ActiveCpuVideo,
    frame: YuvFrame,
    latest_frame: &Arc<Mutex<Option<PendingFrame>>>,
) {
    let w = frame.width;
    let h = frame.height;
    if w == 0 || h == 0 {
        v.decoder.recycle_frame(frame);
        return;
    }
    let image = yuv420_to_color_image(&frame);
    v.decoder.recycle_frame(frame);

    v.frame_seq += 1;
    let mut guard = latest_frame.lock();
    *guard = Some(PendingFrame {
        image,
        frame_seq: v.frame_seq,
    });
}

/// Parse ISO/IEC 14496-15 `avcC` box (`extra_data`) into `(nal_len_size, annex_b_sps_pps)`.
pub fn parse_avcc_to_annex_b(avcc: &[u8]) -> Option<(usize, Vec<u8>)> {
    if avcc.len() < 7 || avcc[0] != 1 {
        return None;
    }
    let nal_len_size = ((avcc[4] & 0x03) as usize) + 1;
    let mut out = Vec::with_capacity(avcc.len() + 16);
    let mut pos = 5usize;

    let num_sps = (avcc[pos] & 0x1F) as usize;
    pos += 1;
    for _ in 0..num_sps {
        if pos + 2 > avcc.len() {
            return None;
        }
        let len = u16::from_be_bytes([avcc[pos], avcc[pos + 1]]) as usize;
        pos += 2;
        if pos + len > avcc.len() {
            return None;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&avcc[pos..pos + len]);
        pos += len;
    }

    if pos >= avcc.len() {
        return Some((nal_len_size, out));
    }
    let num_pps = avcc[pos] as usize;
    pos += 1;
    for _ in 0..num_pps {
        if pos + 2 > avcc.len() {
            return None;
        }
        let len = u16::from_be_bytes([avcc[pos], avcc[pos + 1]]) as usize;
        pos += 2;
        if pos + len > avcc.len() {
            return None;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&avcc[pos..pos + len]);
        pos += len;
    }

    Some((nal_len_size, out))
}

/// Convert an AVCC length-prefixed MP4 video packet into an Annex-B byte stream.
/// Returns `true` if the access unit contains an IDR keyframe slice (NAL type 5).
pub fn avcc_packet_to_annex_b(pkt: &[u8], nal_len_size: usize, out: &mut Vec<u8>) -> bool {
    out.clear();
    let mut pos = 0usize;
    let mut has_idr = false;
    while pos + nal_len_size <= pkt.len() {
        let len = match nal_len_size {
            4 => u32::from_be_bytes([pkt[pos], pkt[pos + 1], pkt[pos + 2], pkt[pos + 3]]) as usize,
            2 => u16::from_be_bytes([pkt[pos], pkt[pos + 1]]) as usize,
            1 => pkt[pos] as usize,
            3 => ((pkt[pos] as usize) << 16) | ((pkt[pos + 1] as usize) << 8) | pkt[pos + 2] as usize,
            _ => return false,
        };
        pos += nal_len_size;
        if len == 0 || pos + len > pkt.len() {
            break;
        }
        let nal_type = pkt[pos] & 0x1F;
        if nal_type == 5 {
            has_idr = true;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&pkt[pos..pos + len]);
        pos += len;
    }
    has_idr
}

/// Fast zero-copy 2×2-block BT.709 YUV420p -> `egui::ColorImage` conversion.
fn yuv420_to_color_image(frame: &YuvFrame) -> ColorImage {
    let w = frame.width;
    let h = frame.height;
    let cw = w / 2;
    let ch = h / 2;
    let mut pixels = vec![Color32::BLACK; w * h];
    let y_plane = &frame.y;
    let u_plane = &frame.u;
    let v_plane = &frame.v;

    if y_plane.len() < w * h || u_plane.len() < cw * ch || v_plane.len() < cw * ch {
        return ColorImage {
            size: [w, h],
            pixels,
        };
    }

    let pairs_h = h / 2;
    let pairs_w = w / 2;
    for cy in 0..pairs_h {
        let y_row0 = (cy * 2) * w;
        let y_row1 = y_row0 + w;
        let c_row = cy * cw;
        for cx in 0..pairs_w {
            let c_idx = c_row + cx;
            let u = u_plane[c_idx] as i32 - 128;
            let v = v_plane[c_idx] as i32 - 128;

            let rv = 459 * v + 128;
            let guv = -55 * u - 136 * v + 128;
            let bu = 541 * u + 128;

            let x0 = cx * 2;
            let x1 = x0 + 1;

            let p00 = y_row0 + x0;
            let c00 = 298 * (y_plane[p00] as i32 - 16);
            pixels[p00] = Color32::from_rgb(
                ((c00 + rv) >> 8).clamp(0, 255) as u8,
                ((c00 + guv) >> 8).clamp(0, 255) as u8,
                ((c00 + bu) >> 8).clamp(0, 255) as u8,
            );

            let p01 = y_row0 + x1;
            let c01 = 298 * (y_plane[p01] as i32 - 16);
            pixels[p01] = Color32::from_rgb(
                ((c01 + rv) >> 8).clamp(0, 255) as u8,
                ((c01 + guv) >> 8).clamp(0, 255) as u8,
                ((c01 + bu) >> 8).clamp(0, 255) as u8,
            );

            let p10 = y_row1 + x0;
            let c10 = 298 * (y_plane[p10] as i32 - 16);
            pixels[p10] = Color32::from_rgb(
                ((c10 + rv) >> 8).clamp(0, 255) as u8,
                ((c10 + guv) >> 8).clamp(0, 255) as u8,
                ((c10 + bu) >> 8).clamp(0, 255) as u8,
            );

            let p11 = y_row1 + x1;
            let c11 = 298 * (y_plane[p11] as i32 - 16);
            pixels[p11] = Color32::from_rgb(
                ((c11 + rv) >> 8).clamp(0, 255) as u8,
                ((c11 + guv) >> 8).clamp(0, 255) as u8,
                ((c11 + bu) >> 8).clamp(0, 255) as u8,
            );
        }
    }

    ColorImage {
        size: [w, h],
        pixels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_avcc_and_converts_avcc_packet_to_annex_b() {
        let avcc = [1u8, 66, 0, 30, 0xFF, 0xE1, 0, 3, 0x67, 0x42, 0x00, 1, 0, 2, 0x68, 0xCE];
        let (nal_len, annex) = parse_avcc_to_annex_b(&avcc).unwrap();
        assert_eq!(nal_len, 4);
        assert_eq!(annex, vec![0, 0, 0, 1, 0x67, 0x42, 0x00, 0, 0, 0, 1, 0x68, 0xCE]);

        let pkt = [0, 0, 0, 3, 0x65, 0x88, 0x84];
        let mut out = Vec::new();
        assert!(avcc_packet_to_annex_b(&pkt, 4, &mut out));
        assert_eq!(out, vec![0, 0, 0, 1, 0x65, 0x88, 0x84]);
    }

    #[test]
    #[ignore]
    fn bench_live_4k_gpu_decode_fps() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let client = crate::ytmusic::YtMusicClient::new();
        // Known 4K60 video (`LXb3EKWsInQ` Costa Rica 4K) & 4K MV (`dQw4w9WgXcQ`)
        let bundle = rt
            .block_on(client.resolve_video_stream("dQw4w9WgXcQ"))
            .expect("resolve 4K video bundle");
        println!(
            "AVAILABLE FORMATS ({}): {:?}",
            bundle.streams.len(),
            bundle
                .streams
                .iter()
                .map(|s| format!("{}x{}@{} ({})", s.width, s.height, s.fps, s.codec.label()))
                .collect::<Vec<_>>()
        );

        let candidates = bundle.ordered_candidates(crate::model::VideoQuality::Auto);
        let cancel = Arc::new(AtomicBool::new(false));
        let gen = Arc::new(AtomicU64::new(1));
        let (mut backend, info) = open_best_backend(
            1,
            &candidates,
            client.http_client(),
            rt.handle(),
            cancel,
            0,
            3840,
            &gen,
        )
        .expect("open GPU 4K video backend");
        println!("OPENED BACKEND: {:?}", info);

        let t0 = Instant::now();
        let mut frames = 0usize;
        let mut pts_log = Vec::new();
        #[cfg(windows)]
        if let ActiveBackend::Gpu {
            ref mut decoder,
            ref mut queued_frame,
            ..
        } = backend
        {
            if let Some(f) = queued_frame.take() {
                pts_log.push(f.pts_ms);
                frames += 1;
            }
            while frames < 90 {
                let Some(f) = decoder.read_next_frame(3840).expect("read frame") else {
                    break;
                };
                if pts_log.len() < 16 {
                    pts_log.push(f.pts_ms);
                }
                frames += 1;
            }
        }
        let elapsed = t0.elapsed();
        println!(
            "GPU BENCH {}x{} ({}): {} frames in {:.2}s = {:.1} fps, pts={:?}",
            info.width,
            info.height,
            info.codec,
            frames,
            elapsed.as_secs_f64(),
            frames as f64 / elapsed.as_secs_f64(),
            pts_log
        );
    }
}
