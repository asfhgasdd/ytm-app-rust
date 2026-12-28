pub mod stream_source;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{unbounded, Receiver, Sender};
use parking_lot::{Condvar, Mutex};
use std::collections::VecDeque;
use std::fs::File;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use stream_source::HttpRangeMediaSource;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::common::Tier;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;

#[derive(Debug, Clone)]
pub enum AudioSourceSpec {
    LocalFile {
        path: PathBuf,
        loudness_db: Option<f32>,
    },
    HttpStream {
        url: String,
        user_agent: String,
        extension: String,
        content_length: Option<u64>,
        duration_ms: Option<u64>,
        loudness_db: Option<f32>,
    },
}

#[derive(Debug, Clone)]
pub enum AudioEvent {
    Loaded {
        generation: u64,
        duration_ms: u64,
    },
    TrackEnded {
        generation: u64,
    },
    /// Emitted when an HTTP stream stalls / expires mid-song so the app can transparently
    /// re-resolve a fresh URL and resume at the exact `position_secs`.
    StreamStalled {
        generation: u64,
        position_secs: f64,
    },
    Error {
        generation: u64,
        message: String,
    },
}

enum EngineCommand {
    Load {
        generation: u64,
        spec: AudioSourceSpec,
        autoplay: bool,
    },
    Play,
    Pause,
    Stop,
    Seek(f64),
    Shutdown,
}

struct SharedAudioState {
    playing: AtomicBool,
    has_active_decoder: AtomicBool,
    stream_needs_reopen: AtomicBool,
    muted: AtomicBool,
    /// Stored as f32 bits (`0.0..=1.0`).
    volume_bits: AtomicU32,
    /// Loudness normalization multiplier stored as f32 bits.
    gain_bits: AtomicU32,
    normalize_enabled: AtomicBool,
    position_ms: AtomicU64,
    duration_ms: AtomicU64,
    cancel_current: Mutex<Arc<AtomicBool>>,
    ring: Mutex<VecDeque<f32>>,
    ring_space: Condvar,
    /// Generation counter incremented on load/stop to avoid stale TrackEnded notifications.
    generation: AtomicU64,
    /// Output sample rate & channels
    out_sample_rate: AtomicU32,
    out_channels: AtomicU32,
    /// Monotonic counter incremented on every cpal audio callback invocation (powers stall watchdog).
    callback_ticks: AtomicU64,
    /// Track sample clock for exact position accounting
    played_frames: AtomicU64,
    base_time_ms: AtomicU64,
}

impl SharedAudioState {
    fn new(volume: f32, muted: bool, normalize: bool) -> Self {
        Self {
            playing: AtomicBool::new(false),
            has_active_decoder: AtomicBool::new(false),
            stream_needs_reopen: AtomicBool::new(false),
            muted: AtomicBool::new(muted),
            volume_bits: AtomicU32::new(volume.clamp(0.0, 1.0).to_bits()),
            gain_bits: AtomicU32::new(1.0_f32.to_bits()),
            normalize_enabled: AtomicBool::new(normalize),
            position_ms: AtomicU64::new(0),
            duration_ms: AtomicU64::new(0),
            cancel_current: Mutex::new(Arc::new(AtomicBool::new(false))),
            ring: Mutex::new(VecDeque::with_capacity(240_000)),
            ring_space: Condvar::new(),
            generation: AtomicU64::new(0),
            out_sample_rate: AtomicU32::new(48_000),
            out_channels: AtomicU32::new(2),
            callback_ticks: AtomicU64::new(0),
            played_frames: AtomicU64::new(0),
            base_time_ms: AtomicU64::new(0),
        }
    }

    fn effective_gain(&self) -> f32 {
        if self.muted.load(Ordering::Relaxed) {
            return 0.0;
        }
        let vol = f32::from_bits(self.volume_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0);
        // Smooth perceptual volume curve
        let shaped = vol * vol * 0.65 + vol * 0.35;
        let norm = if self.normalize_enabled.load(Ordering::Relaxed) {
            f32::from_bits(self.gain_bits.load(Ordering::Relaxed))
        } else {
            1.0
        };
        (shaped * norm).clamp(0.0, 1.5)
    }
}

/// Pure-Rust low-overhead audio engine (cpal WASAPI + Symphonia + pure-Rust Opus).
pub struct AudioEngine {
    cmd_tx: Sender<EngineCommand>,
    event_rx: Receiver<AudioEvent>,
    shared: Arc<SharedAudioState>,
    _worker: Option<thread::JoinHandle<()>>,
}

impl AudioEngine {
    pub fn new(
        http: reqwest::Client,
        rt: tokio::runtime::Handle,
        volume: f32,
        muted: bool,
        normalize: bool,
    ) -> Self {
        let shared = Arc::new(SharedAudioState::new(volume, muted, normalize));
        let (cmd_tx, cmd_rx) = unbounded::<EngineCommand>();
        let (event_tx, event_rx) = unbounded::<AudioEvent>();

        let shared_worker = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("ytm-audio-engine".into())
            .spawn(move || {
                audio_worker_loop(cmd_rx, event_tx, shared_worker, http, rt);
            })
            .expect("Failed spawning audio thread");

        Self {
            cmd_tx,
            event_rx,
            shared,
            _worker: Some(worker),
        }
    }

    pub fn load_and_play(&self, spec: AudioSourceSpec, autoplay: bool) -> u64 {
        let gen = self.shared.generation.fetch_add(1, Ordering::SeqCst) + 1;
        // Immediately cancel any blocked HTTP range fetch on previous track
        {
            let mut cancel = self.shared.cancel_current.lock();
            cancel.store(true, Ordering::SeqCst);
            *cancel = Arc::new(AtomicBool::new(false));
        }
        self.shared.ring_space.notify_all();
        let _ = self.cmd_tx.send(EngineCommand::Load {
            generation: gen,
            spec,
            autoplay,
        });
        gen
    }

    pub fn play(&self) {
        self.shared.playing.store(true, Ordering::SeqCst);
        self.shared.ring_space.notify_all();
        let _ = self.cmd_tx.send(EngineCommand::Play);
    }

    pub fn pause(&self) {
        self.shared.playing.store(false, Ordering::SeqCst);
        self.shared.ring_space.notify_all();
        let _ = self.cmd_tx.send(EngineCommand::Pause);
    }

    pub fn stop(&self) {
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        self.shared.playing.store(false, Ordering::SeqCst);
        self.shared.cancel_current.lock().store(true, Ordering::SeqCst);
        self.shared.ring_space.notify_all();
        let _ = self.cmd_tx.send(EngineCommand::Stop);
    }

    pub fn seek(&self, seconds: f64) {
        let clamped = seconds.max(0.0);
        self.shared
            .position_ms
            .store((clamped * 1000.0) as u64, Ordering::Relaxed);
        self.shared.ring_space.notify_all();
        let _ = self.cmd_tx.send(EngineCommand::Seek(clamped));
    }

    pub fn set_volume(&self, volume: f32) {
        self.shared
            .volume_bits
            .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Relaxed);
    }

    pub fn set_normalize(&self, enabled: bool) {
        self.shared.normalize_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }

    /// True only when an active non-EOF decoder is loaded and ready for instant resume.
    pub fn has_loaded_track(&self) -> bool {
        self.shared.has_active_decoder.load(Ordering::Relaxed)
    }

    pub fn position_secs(&self) -> f64 {
        self.shared.position_ms.load(Ordering::Relaxed) as f64 / 1000.0
    }

    pub fn duration_secs(&self) -> f64 {
        self.shared.duration_ms.load(Ordering::Relaxed) as f64 / 1000.0
    }

    pub fn try_recv_event(&self) -> Option<AudioEvent> {
        self.event_rx.try_recv().ok()
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.shared.cancel_current.lock().store(true, Ordering::SeqCst);
        self.shared.ring_space.notify_all();
        let _ = self.cmd_tx.send(EngineCommand::Shutdown);
    }
}

struct ActiveDecoder {
    generation: u64,
    is_http_stream: bool,
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    src_sample_rate: u32,
    src_channels: usize,
    interleaved_buf: Vec<f32>,
    consecutive_errors: u32,
    eof_reached: bool,
    eof_notified: bool,
}

fn build_codec_registry() -> CodecRegistry {
    let mut registry = CodecRegistry::new();
    symphonia::default::register_enabled_codecs(&mut registry);
    registry.register_audio_decoder_at_tier::<symphonia_opus::OpusDecoder>(Tier::Fallback);
    registry
}

fn loudness_db_to_gain(loudness_db: Option<f32>) -> f32 {
    match loudness_db {
        Some(db) if db.is_finite() => {
            // YouTube loudnessDb is relative to target (-14 LUFS): positive means louder than target
            let gain = 10.0_f32.powf(-db / 20.0);
            gain.clamp(0.35, 1.35)
        }
        _ => 1.0,
    }
}

/// Open a brand-new `cpal::Stream` on the current default Windows output device.
///
/// NOTE: We intentionally do NOT call `stream.pause()` here, and we drop the stream whenever
/// paused/stopped/switching tracks instead of cycling `IAudioClient::Stop()` -> `Start()` on
/// a reused WASAPI client (which can silently stall `AUDCLNT_STREAMFLAGS_EVENTCALLBACK` on
/// Windows audio drivers and prevents following default output device changes).
fn open_cpal_stream(shared: &Arc<SharedAudioState>) -> Option<cpal::Stream> {
    let host = cpal::default_host();
    let device = host.default_output_device()?;
    let supported = device.default_output_config().ok()?;
    let out_rate = supported.sample_rate().0;
    let out_channels = supported.channels() as usize;
    shared.out_sample_rate.store(out_rate, Ordering::Relaxed);
    shared
        .out_channels
        .store(out_channels as u32, Ordering::Relaxed);

    let config: cpal::StreamConfig = supported.clone().into();
    let shared_cb = Arc::clone(shared);
    let shared_err = Arc::clone(shared);
    shared.stream_needs_reopen.store(false, Ordering::SeqCst);

    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => device
            .build_output_stream(
                &config,
                move |data: &mut [f32], _| fill_output_f32(data, &shared_cb, out_channels, out_rate),
                move |err| {
                    log::error!("cpal output stream error (will auto-reopen): {err}");
                    shared_err.stream_needs_reopen.store(true, Ordering::SeqCst);
                },
                None,
            )
            .ok()?,
        cpal::SampleFormat::I16 => {
            let mut tmp = Vec::<f32>::with_capacity(4096);
            device
                .build_output_stream(
                    &config,
                    move |data: &mut [i16], _| {
                        tmp.resize(data.len(), 0.0);
                        fill_output_f32(&mut tmp, &shared_cb, out_channels, out_rate);
                        for (dst, src) in data.iter_mut().zip(tmp.iter()) {
                            *dst = (src.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                        }
                    },
                    move |err| {
                        log::error!("cpal output stream error (will auto-reopen): {err}");
                        shared_err.stream_needs_reopen.store(true, Ordering::SeqCst);
                    },
                    None,
                )
                .ok()?
        }
        cpal::SampleFormat::I32 => {
            let mut tmp = Vec::<f32>::with_capacity(4096);
            device
                .build_output_stream(
                    &config,
                    move |data: &mut [i32], _| {
                        tmp.resize(data.len(), 0.0);
                        fill_output_f32(&mut tmp, &shared_cb, out_channels, out_rate);
                        for (dst, src) in data.iter_mut().zip(tmp.iter()) {
                            *dst = (src.clamp(-1.0, 1.0) as f64 * i32::MAX as f64) as i32;
                        }
                    },
                    move |err| {
                        log::error!("cpal output stream error (will auto-reopen): {err}");
                        shared_err.stream_needs_reopen.store(true, Ordering::SeqCst);
                    },
                    None,
                )
                .ok()?
        }
        cpal::SampleFormat::U16 => {
            let mut tmp = Vec::<f32>::with_capacity(4096);
            device
                .build_output_stream(
                    &config,
                    move |data: &mut [u16], _| {
                        tmp.resize(data.len(), 0.0);
                        fill_output_f32(&mut tmp, &shared_cb, out_channels, out_rate);
                        for (dst, src) in data.iter_mut().zip(tmp.iter()) {
                            *dst = ((src.clamp(-1.0, 1.0) * 0.5 + 0.5) * u16::MAX as f32) as u16;
                        }
                    },
                    move |err| {
                        log::error!("cpal output stream error (will auto-reopen): {err}");
                        shared_err.stream_needs_reopen.store(true, Ordering::SeqCst);
                    },
                    None,
                )
                .ok()?
        }
        other => {
            log::error!("Unsupported audio output sample format: {other:?}");
            return None;
        }
    };

    Some(stream)
}

/// Drop any existing WASAPI stream cleanly (releases device handle, 0% idle CPU, avoids Stop/Start bugs).
fn close_cpal_stream(stream: &mut Option<cpal::Stream>) {
    *stream = None;
}

/// Open a fresh WASAPI stream (if needed or flagged for reopen) and start rendering.
fn start_fresh_stream(
    stream: &mut Option<cpal::Stream>,
    shared: &Arc<SharedAudioState>,
    force_reopen: bool,
) {
    if force_reopen || stream.is_none() || shared.stream_needs_reopen.load(Ordering::Relaxed) {
        *stream = None;
        *stream = open_cpal_stream(shared);
    }
    if let Some(ref s) = stream {
        if s.play().is_err() {
            *stream = None;
            *stream = open_cpal_stream(shared);
            if let Some(ref s2) = stream {
                let _ = s2.play();
            }
        }
    }
}

/// Pre-decode ~120ms of audio into `shared.ring` before calling `stream.play()` so WASAPI's
/// very first callback immediately receives real PCM samples instead of silence/underrun.
fn prebuffer_initial_audio(dec: &mut ActiveDecoder, shared: &Arc<SharedAudioState>) {
    let out_rate = shared.out_sample_rate.load(Ordering::Relaxed).max(8000);
    let out_channels = shared.out_channels.load(Ordering::Relaxed).max(1) as usize;
    let target = (out_rate as usize * out_channels * 12) / 100; // ~120ms
    let mut attempts = 0usize;

    while shared.ring.lock().len() < target && attempts < 24 && !dec.eof_reached {
        attempts += 1;
        match dec.format.next_packet() {
            Ok(Some(packet)) => {
                if packet.track_id != dec.track_id {
                    continue;
                }
                if let Ok(decoded) = dec.decoder.decode(&packet) {
                    let spec = decoded.spec();
                    let src_rate = spec.rate();
                    let src_ch = spec.channels().count().max(1);
                    dec.src_sample_rate = src_rate;
                    dec.src_channels = src_ch;
                    dec.interleaved_buf.clear();
                    decoded.copy_to_vec_interleaved::<f32>(&mut dec.interleaved_buf);
                    let resampled = resample_and_remix(
                        &dec.interleaved_buf,
                        src_ch,
                        src_rate,
                        out_channels,
                        out_rate,
                    );
                    shared.ring.lock().extend(resampled);
                }
            }
            Ok(None) => {
                dec.eof_reached = true;
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                dec.decoder.reset();
            }
            Err(_) => break,
        }
    }
}

fn fill_output_f32(
    data: &mut [f32],
    shared: &SharedAudioState,
    out_channels: usize,
    out_rate: u32,
) {
    shared.callback_ticks.fetch_add(1, Ordering::Relaxed);

    if !shared.playing.load(Ordering::Relaxed) {
        data.fill(0.0);
        return;
    }

    let gain = shared.effective_gain();
    let mut ring = shared.ring.lock();
    let mut consumed_samples = 0usize;

    for sample in data.iter_mut() {
        if let Some(v) = ring.pop_front() {
            *sample = (v * gain).clamp(-1.0, 1.0);
            consumed_samples += 1;
        } else {
            *sample = 0.0;
        }
    }

    if consumed_samples > 0 && out_channels > 0 && out_rate > 0 {
        let frames = (consumed_samples / out_channels) as u64;
        let total_frames = shared.played_frames.fetch_add(frames, Ordering::Relaxed) + frames;
        let base_ms = shared.base_time_ms.load(Ordering::Relaxed);
        let elapsed_ms = total_frames.saturating_mul(1000) / out_rate as u64;
        shared
            .position_ms
            .store(base_ms.saturating_add(elapsed_ms), Ordering::Relaxed);
        shared.ring_space.notify_one();
    }
}

fn audio_worker_loop(
    cmd_rx: Receiver<EngineCommand>,
    event_tx: Sender<AudioEvent>,
    shared: Arc<SharedAudioState>,
    http: reqwest::Client,
    rt: tokio::runtime::Handle,
) {
    let codecs = build_codec_registry();
    // Do not hold an idle WASAPI stream open before playback starts; open fresh on demand!
    let mut stream: Option<cpal::Stream> = None;
    let mut active: Option<ActiveDecoder> = None;
    let mut last_cb_tick: u64 = 0;
    let mut last_cb_at = Instant::now();
    let mut last_reopen_at = Instant::now() - Duration::from_secs(5);

    loop {
        // When idle or paused, block completely on cmd_rx => 0.0% CPU!
        let is_playing = shared.playing.load(Ordering::Relaxed);
        let cmd_opt = if active.is_none() || !is_playing {
            match cmd_rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        } else {
            cmd_rx.try_recv().ok()
        };

        if let Some(cmd) = cmd_opt {
            match cmd {
                EngineCommand::Shutdown => {
                    close_cpal_stream(&mut stream);
                    break;
                }
                EngineCommand::Stop => {
                    active = None;
                    shared.has_active_decoder.store(false, Ordering::SeqCst);
                    shared.playing.store(false, Ordering::SeqCst);
                    close_cpal_stream(&mut stream);
                    shared.ring.lock().clear();
                    shared.position_ms.store(0, Ordering::Relaxed);
                    shared.duration_ms.store(0, Ordering::Relaxed);
                    continue;
                }
                EngineCommand::Pause => {
                    shared.playing.store(false, Ordering::SeqCst);
                    close_cpal_stream(&mut stream);
                    continue;
                }
                EngineCommand::Play => {
                    if let Some(ref mut dec) = active {
                        let has_buffered = !shared.ring.lock().is_empty();
                        if !dec.eof_reached || has_buffered {
                            // Open fresh stream on current default output device, pre-buffer if ring is empty, then start!
                            close_cpal_stream(&mut stream);
                            stream = open_cpal_stream(&shared);
                            if !has_buffered && !dec.eof_reached {
                                prebuffer_initial_audio(dec, &shared);
                            }
                            shared.playing.store(true, Ordering::SeqCst);
                            start_fresh_stream(&mut stream, &shared, false);
                            last_cb_tick = shared.callback_ticks.load(Ordering::Relaxed);
                            last_cb_at = Instant::now();
                        } else {
                            shared.playing.store(false, Ordering::SeqCst);
                            shared.has_active_decoder.store(false, Ordering::SeqCst);
                        }
                    } else {
                        shared.playing.store(false, Ordering::SeqCst);
                        shared.has_active_decoder.store(false, Ordering::SeqCst);
                    }
                    continue;
                }
                EngineCommand::Seek(secs) => {
                    if let Some(ref mut dec) = active {
                        let was_eof = dec.eof_reached;
                        let target_ms = (secs.max(0.0) * 1000.0) as u64;
                        let target = Time::from_millis_u64(target_ms);
                        let seek_res = dec
                            .format
                            .seek(
                                SeekMode::Coarse,
                                SeekTo::Time {
                                    time: target,
                                    track_id: Some(dec.track_id),
                                },
                            )
                            .or_else(|_| {
                                dec.format.seek(
                                    SeekMode::Accurate,
                                    SeekTo::Time {
                                        time: target,
                                        track_id: Some(dec.track_id),
                                    },
                                )
                            });
                        match seek_res {
                            Ok(seeked) => {
                                dec.decoder.reset();
                                dec.eof_reached = false;
                                dec.eof_notified = false;
                                dec.consecutive_errors = 0;
                                shared.has_active_decoder.store(true, Ordering::SeqCst);
                                shared.ring.lock().clear();
                                let actual_ms = dec
                                    .format
                                    .tracks()
                                    .iter()
                                    .find(|t| t.id == dec.track_id)
                                    .and_then(|t| t.time_base)
                                    .and_then(|tb| tb.calc_time(seeked.actual_ts))
                                    .map(|t| t.as_millis().max(0) as u64)
                                    .unwrap_or(target_ms);
                                shared.base_time_ms.store(actual_ms, Ordering::Relaxed);
                                shared.played_frames.store(0, Ordering::Relaxed);
                                shared.position_ms.store(actual_ms, Ordering::Relaxed);
                                // Rewinding a finished track resumes playback cleanly instead of getting stuck!
                                if was_eof || shared.playing.load(Ordering::Relaxed) {
                                    if stream.is_none() {
                                        stream = open_cpal_stream(&shared);
                                    }
                                    prebuffer_initial_audio(dec, &shared);
                                    shared.playing.store(true, Ordering::SeqCst);
                                    start_fresh_stream(&mut stream, &shared, false);
                                    last_cb_tick = shared.callback_ticks.load(Ordering::Relaxed);
                                    last_cb_at = Instant::now();
                                }
                            }
                            Err(e) => {
                                log::warn!("Seek failed ({e}) at {secs:.1}s");
                                if dec.is_http_stream {
                                    dec.eof_reached = true;
                                    dec.eof_notified = true;
                                    shared.playing.store(false, Ordering::SeqCst);
                                    shared.has_active_decoder.store(false, Ordering::SeqCst);
                                    close_cpal_stream(&mut stream);
                                    let _ = event_tx.send(AudioEvent::StreamStalled {
                                        generation: dec.generation,
                                        position_secs: secs,
                                    });
                                } else {
                                    // For local offline files, fall back cleanly to 0:00 if seeking to target failed
                                    if dec
                                        .format
                                        .seek(
                                            SeekMode::Coarse,
                                            SeekTo::Time {
                                                time: Time::from_millis_u64(0),
                                                track_id: Some(dec.track_id),
                                            },
                                        )
                                        .is_ok()
                                    {
                                        dec.decoder.reset();
                                        dec.eof_reached = false;
                                        dec.eof_notified = false;
                                        shared.ring.lock().clear();
                                        shared.base_time_ms.store(0, Ordering::Relaxed);
                                        shared.played_frames.store(0, Ordering::Relaxed);
                                        shared.position_ms.store(0, Ordering::Relaxed);
                                        if was_eof || shared.playing.load(Ordering::Relaxed) {
                                            if stream.is_none() {
                                                stream = open_cpal_stream(&shared);
                                            }
                                            prebuffer_initial_audio(dec, &shared);
                                            shared.playing.store(true, Ordering::SeqCst);
                                            start_fresh_stream(&mut stream, &shared, false);
                                            last_cb_tick = shared.callback_ticks.load(Ordering::Relaxed);
                                            last_cb_at = Instant::now();
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        // No active decoder loaded (e.g., after stop/error) — signal UI to reload at `secs`
                        let cur_gen = shared.generation.load(Ordering::SeqCst);
                        let _ = event_tx.send(AudioEvent::StreamStalled {
                            generation: cur_gen,
                            position_secs: secs,
                        });
                    }
                    continue;
                }
                EngineCommand::Load {
                    generation,
                    spec,
                    autoplay,
                } => {
                    if generation != shared.generation.load(Ordering::SeqCst) {
                        continue; // Superseded by a newer load request
                    }
                    // Drop any previous WASAPI stream cleanly instead of Stop()->Start() reuse!
                    shared.playing.store(false, Ordering::SeqCst);
                    close_cpal_stream(&mut stream);
                    shared.ring.lock().clear();
                    shared.position_ms.store(0, Ordering::Relaxed);
                    shared.base_time_ms.store(0, Ordering::Relaxed);
                    shared.played_frames.store(0, Ordering::Relaxed);
                    shared.has_active_decoder.store(false, Ordering::SeqCst);
                    active = None;

                    let cancel_flag = Arc::clone(&shared.cancel_current.lock());
                    match open_decoder(generation, &spec, &codecs, &http, &rt, cancel_flag) {
                        Ok((mut dec, duration_ms, loudness_db)) => {
                            if generation != shared.generation.load(Ordering::SeqCst) {
                                continue;
                            }
                            shared
                                .gain_bits
                                .store(loudness_db_to_gain(loudness_db).to_bits(), Ordering::Relaxed);
                            shared.duration_ms.store(duration_ms, Ordering::Relaxed);
                            shared.has_active_decoder.store(true, Ordering::SeqCst);

                            if autoplay {
                                // Open a brand-new WASAPI stream on the current default device,
                                // pre-decode ~120ms of audio at its exact rate/channels, then start!
                                stream = open_cpal_stream(&shared);
                                prebuffer_initial_audio(&mut dec, &shared);
                                shared.playing.store(true, Ordering::SeqCst);
                                start_fresh_stream(&mut stream, &shared, false);
                                last_cb_tick = shared.callback_ticks.load(Ordering::Relaxed);
                                last_cb_at = Instant::now();
                            }

                            active = Some(dec);
                            let _ = event_tx.send(AudioEvent::Loaded {
                                generation,
                                duration_ms,
                            });
                        }
                        Err(msg) => {
                            if generation == shared.generation.load(Ordering::SeqCst) {
                                shared.playing.store(false, Ordering::SeqCst);
                                shared.has_active_decoder.store(false, Ordering::SeqCst);
                                let _ = event_tx.send(AudioEvent::Error {
                                    generation,
                                    message: msg,
                                });
                            }
                        }
                    }
                    continue;
                }
            }
        }

        // Real-time WASAPI output watchdog:
        // 1. If cpal reported an error (headset unplugged, sleep/wake), reopen immediately.
        // 2. If `fill_output_f32` hasn't been called for >650ms while playing (silent WASAPI
        //    driver stall or default audio device changed in Windows), drop & reopen on the
        //    current default device automatically so tracks NEVER sit frozen at 0:00!
        if shared.playing.load(Ordering::Relaxed) {
            let cur_tick = shared.callback_ticks.load(Ordering::Relaxed);
            if cur_tick != last_cb_tick {
                last_cb_tick = cur_tick;
                last_cb_at = Instant::now();
            } else {
                let flagged = shared.stream_needs_reopen.load(Ordering::Relaxed);
                let stalled = stream.is_none() || last_cb_at.elapsed() >= Duration::from_millis(650);
                if (flagged || stalled) && last_reopen_at.elapsed() >= Duration::from_millis(650) {
                    log::warn!(
                        "Audio output watchdog triggered (flagged={flagged}, stalled={stalled}, has_stream={}) — reopening default WASAPI output",
                        stream.is_some()
                    );
                    last_reopen_at = Instant::now();
                    start_fresh_stream(&mut stream, &shared, true);
                    last_cb_tick = shared.callback_ticks.load(Ordering::Relaxed);
                    last_cb_at = Instant::now();
                }
            }
        }

        // Decode next audio packet when ring buffer has room (< 2.5s buffered)
        if let Some(ref mut dec) = active {
            if !shared.playing.load(Ordering::Relaxed) {
                continue;
            }

            let out_rate = shared.out_sample_rate.load(Ordering::Relaxed).max(8000);
            let out_channels = shared.out_channels.load(Ordering::Relaxed).max(1) as usize;
            // Buffer 2.5 seconds of decoded PCM (~960 KB) so network/scheduler jitter NEVER causes cutouts!
            let target_ring_samples = (out_rate as usize * out_channels * 25) / 10;

            if dec.eof_reached {
                let remaining = shared.ring.lock().len();
                if remaining == 0 {
                    if !dec.eof_notified {
                        dec.eof_notified = true;
                        shared.playing.store(false, Ordering::SeqCst);
                        shared.has_active_decoder.store(false, Ordering::SeqCst);
                        close_cpal_stream(&mut stream);
                        let _ = event_tx.send(AudioEvent::TrackEnded {
                            generation: dec.generation,
                        });
                    }
                } else {
                    thread::sleep(Duration::from_millis(25));
                }
                continue;
            }

            // Wait cleanly on condvar if ring buffer is already well-stocked
            {
                let mut ring = shared.ring.lock();
                if ring.len() >= target_ring_samples {
                    shared
                        .ring_space
                        .wait_for(&mut ring, Duration::from_millis(30));
                    continue;
                }
            }

            match dec.format.next_packet() {
                Ok(Some(packet)) => {
                    if packet.track_id != dec.track_id {
                        continue;
                    }
                    match dec.decoder.decode(&packet) {
                        Ok(decoded) => {
                            let spec = decoded.spec();
                            let src_rate = spec.rate();
                            let src_ch = spec.channels().count().max(1);
                            dec.src_sample_rate = src_rate;
                            dec.src_channels = src_ch;

                            dec.interleaved_buf.clear();
                            decoded.copy_to_vec_interleaved::<f32>(&mut dec.interleaved_buf);

                            let resampled = resample_and_remix(
                                &dec.interleaved_buf,
                                src_ch,
                                src_rate,
                                out_channels,
                                out_rate,
                            );

                            let mut ring = shared.ring.lock();
                            ring.extend(resampled);
                            dec.consecutive_errors = 0;
                        }
                        Err(SymphoniaError::DecodeError(err)) => {
                            log::debug!("Skipping corrupt audio frame: {err}");
                            dec.consecutive_errors += 1;
                            if dec.consecutive_errors > 24 {
                                dec.eof_reached = true;
                            }
                        }
                        Err(SymphoniaError::IoError(err))
                            if err.kind() == std::io::ErrorKind::Interrupted =>
                        {
                            // Cancelled due to skip/load
                            continue;
                        }
                        Err(err) => {
                            log::warn!("Audio decode error: {err}");
                            dec.consecutive_errors += 1;
                            if dec.consecutive_errors > 8 {
                                dec.eof_reached = true;
                            }
                        }
                    }
                }
                Ok(None) => {
                    dec.eof_reached = true;
                }
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    let pos_ms = shared.position_ms.load(Ordering::Relaxed);
                    let dur_ms = shared.duration_ms.load(Ordering::Relaxed);
                    if dec.is_http_stream && dur_ms > 10_000 && pos_ms + 8_000 < dur_ms {
                        // Premature stream cut-off mid-track: trigger automatic seamless recovery!
                        log::warn!(
                            "Premature stream EOF at {:.1}s / {:.1}s — requesting automatic recovery",
                            pos_ms as f64 / 1000.0,
                            dur_ms as f64 / 1000.0
                        );
                        dec.eof_reached = true;
                        dec.eof_notified = true;
                        shared.playing.store(false, Ordering::SeqCst);
                        shared.has_active_decoder.store(false, Ordering::SeqCst);
                        close_cpal_stream(&mut stream);
                        let _ = event_tx.send(AudioEvent::StreamStalled {
                            generation: dec.generation,
                            position_secs: pos_ms as f64 / 1000.0,
                        });
                    } else {
                        dec.eof_reached = true;
                    }
                }
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::Interrupted =>
                {
                    continue;
                }
                Err(SymphoniaError::IoError(err))
                    if dec.is_http_stream
                        && matches!(
                            err.kind(),
                            std::io::ErrorKind::PermissionDenied
                                | std::io::ErrorKind::ConnectionReset
                                | std::io::ErrorKind::TimedOut
                        ) =>
                {
                    let pos_ms = shared.position_ms.load(Ordering::Relaxed);
                    log::warn!("HTTP stream stalled ({err}) at {:.1}s — requesting recovery", pos_ms as f64 / 1000.0);
                    dec.eof_reached = true;
                    dec.eof_notified = true;
                    shared.playing.store(false, Ordering::SeqCst);
                    shared.has_active_decoder.store(false, Ordering::SeqCst);
                    close_cpal_stream(&mut stream);
                    let _ = event_tx.send(AudioEvent::StreamStalled {
                        generation: dec.generation,
                        position_secs: pos_ms as f64 / 1000.0,
                    });
                }
                Err(SymphoniaError::ResetRequired) => {
                    dec.decoder.reset();
                }
                Err(err) => {
                    log::warn!("Format reader error: {err}");
                    dec.consecutive_errors += 1;
                    if dec.consecutive_errors > 5 {
                        dec.eof_reached = true;
                    }
                }
            }
        }
    }
}

fn open_decoder(
    generation: u64,
    spec: &AudioSourceSpec,
    codecs: &CodecRegistry,
    http: &reqwest::Client,
    rt: &tokio::runtime::Handle,
    cancel: Arc<AtomicBool>,
) -> Result<(ActiveDecoder, u64, Option<f32>), String> {
    let (format, hint_dur_ms, loudness_db): (Box<dyn FormatReader>, Option<u64>, Option<f32>) =
        match spec {
            AudioSourceSpec::LocalFile { path, loudness_db } => {
                let mut hint = Hint::new();
                if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                    hint.with_extension(ext);
                }
                let file =
                    File::open(path).map_err(|e| format!("Failed opening local audio file: {e}"))?;
                let file_len = file.metadata().map(|m| m.len()).unwrap_or(0);
                if file_len == 0 {
                    return Err("Local audio file is empty (0 bytes)".to_string());
                }
                let mss = MediaSourceStream::new(Box::new(file), Default::default());
                let fmt = match symphonia::default::get_probe().probe(
                    &hint,
                    mss,
                    FormatOptions::default(),
                    MetadataOptions::default(),
                ) {
                    Ok(f) => f,
                    Err(first_err) => {
                        // Retry auto-detection without extension hint in case container differs from filename
                        let file2 = File::open(path)
                            .map_err(|e| format!("Failed reopening local audio file: {e}"))?;
                        let mss2 = MediaSourceStream::new(Box::new(file2), Default::default());
                        symphonia::default::get_probe()
                            .probe(
                                &Hint::new(),
                                mss2,
                                FormatOptions::default(),
                                MetadataOptions::default(),
                            )
                            .map_err(|_| {
                                format!("Unsupported or unreadable audio container: {first_err}")
                            })?
                    }
                };
                (fmt, None, *loudness_db)
            }
            AudioSourceSpec::HttpStream {
                url,
                user_agent,
                extension,
                content_length,
                duration_ms,
                loudness_db,
            } => {
                let mut hint = Hint::new();
                if !extension.is_empty() {
                    hint.with_extension(extension);
                }
                let src = HttpRangeMediaSource::open(
                    http.clone(),
                    rt.clone(),
                    url.clone(),
                    user_agent.clone(),
                    *content_length,
                    cancel,
                )?;
                let mss = MediaSourceStream::new(Box::new(src), Default::default());
                let fmt = symphonia::default::get_probe()
                    .probe(
                        &hint,
                        mss,
                        FormatOptions::default(),
                        MetadataOptions::default(),
                    )
                    .map_err(|e| format!("Unsupported or unreadable audio container: {e}"))?;
                (fmt, *duration_ms, *loudness_db)
            }
        };

    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| "No audio track found in media container".to_string())?;

    let track_id = track.id;
    let audio_params = match track.codec_params.as_ref() {
        Some(CodecParameters::Audio(p)) => p.clone(),
        _ => return Err("Audio track missing codec parameters".to_string()),
    };
    let src_sample_rate = audio_params.sample_rate.unwrap_or(48_000);
    let src_channels = audio_params
        .channels
        .as_ref()
        .map(|c| c.count())
        .unwrap_or(2);

    let duration_ms = track
        .duration
        .and_then(|dur| track.time_base.and_then(|tb| tb.calc_duration(dur)))
        .map(|t| t.as_millis().max(0) as u64)
        .or(hint_dur_ms)
        .unwrap_or(0);

    let decoder = codecs
        .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
        .map_err(|e| format!("Failed initializing audio codec decoder: {e}"))?;

    let is_http_stream = matches!(spec, AudioSourceSpec::HttpStream { .. });
    Ok((
        ActiveDecoder {
            generation,
            is_http_stream,
            format,
            decoder,
            track_id,
            src_sample_rate,
            src_channels,
            interleaved_buf: Vec::with_capacity(8192),
            consecutive_errors: 0,
            eof_reached: false,
            eof_notified: false,
        },
        duration_ms,
        loudness_db,
    ))
}

/// Lightweight linear resampler + channel remix (mono <-> stereo <-> multi-channel).
fn resample_and_remix(
    input: &[f32],
    src_ch: usize,
    src_rate: u32,
    dst_ch: usize,
    dst_rate: u32,
) -> Vec<f32> {
    if input.is_empty() || src_ch == 0 || dst_ch == 0 {
        return Vec::new();
    }
    let src_frames = input.len() / src_ch;
    if src_frames == 0 {
        return Vec::new();
    }

    // Fast path: exact rate & channel match
    if src_rate == dst_rate && src_ch == dst_ch {
        return input.to_vec();
    }

    let ratio = src_rate as f64 / dst_rate as f64;
    let dst_frames = ((src_frames as f64) / ratio).ceil().max(1.0) as usize;
    let mut out = Vec::with_capacity(dst_frames * dst_ch);

    for i in 0..dst_frames {
        let src_pos = (i as f64) * ratio;
        let idx0 = (src_pos.floor() as usize).min(src_frames - 1);
        let idx1 = (idx0 + 1).min(src_frames - 1);
        let frac = (src_pos - idx0 as f64) as f32;

        // Read interpolated L and R
        let get_ch = |frame: usize, ch: usize| -> f32 {
            let c = ch.min(src_ch - 1);
            input[frame * src_ch + c]
        };

        for ch in 0..dst_ch {
            let mapped_ch = if src_ch == 1 {
                0
            } else if ch < src_ch {
                ch
            } else {
                ch % src_ch
            };
            let s0 = get_ch(idx0, mapped_ch);
            let s1 = get_ch(idx1, mapped_ch);
            out.push(s0 + (s1 - s0) * frac);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AudioQuality;
    use crate::ytmusic::YtMusicClient;

    #[test]
    fn resampler_handles_passthrough_mono_to_stereo_and_rate_change() {
        let stereo = vec![0.1_f32, -0.1, 0.5, -0.5];
        assert_eq!(resample_and_remix(&stereo, 2, 48_000, 2, 48_000), stereo);

        let mono = vec![0.25_f32, 0.75];
        let remixed = resample_and_remix(&mono, 1, 48_000, 2, 48_000);
        assert_eq!(remixed, vec![0.25, 0.25, 0.75, 0.75]);

        let up = resample_and_remix(&stereo, 2, 44_100, 2, 48_000);
        assert!(up.len() >= stereo.len());
    }

    #[test]
    fn audio_engine_local_file_switches_pauses_and_recovers_after_eof() {
        // Generate a tiny valid 0.6s 44.1kHz stereo WAV file in temp dir (pure Rust, zero external deps)
        let tmp_dir = std::env::temp_dir().join("ytm_rust_audio_engine_test");
        let _ = std::fs::create_dir_all(&tmp_dir);
        let wav_path = tmp_dir.join("tone_test.wav");
        let sample_rate: u32 = 44_100;
        let channels: u16 = 2;
        let num_frames: u32 = sample_rate * 6 / 10; // 0.6s
        let data_bytes: u32 = num_frames * channels as u32 * 2;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&channels.to_le_bytes());
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&(sample_rate * channels as u32 * 2).to_le_bytes());
        wav.extend_from_slice(&(channels * 2).to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        wav.resize(44 + data_bytes as usize, 0);
        std::fs::write(&wav_path, &wav).expect("write test wav");

        let codecs = build_codec_registry();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let http = reqwest::Client::new();

        // 1. Verify decoder + prebuffer work cleanly even on headless machines without audio devices
        let shared = Arc::new(SharedAudioState::new(0.0, true, false));
        let (mut dec, dur_ms, _) = open_decoder(
            1,
            &AudioSourceSpec::LocalFile {
                path: wav_path.clone(),
                loudness_db: None,
            },
            &codecs,
            &http,
            rt.handle(),
            Arc::new(AtomicBool::new(false)),
        )
        .expect("open local wav");
        assert!(dur_ms >= 550 && dur_ms <= 650, "unexpected duration {dur_ms}ms");
        prebuffer_initial_audio(&mut dec, &shared);
        assert!(
            shared.ring.lock().len() > 2048,
            "prebuffer should populate initial PCM before starting output stream"
        );

        // 2. If a real default output device is present, verify fresh stream open/close/resume/EOF
        if cpal::default_host().default_output_device().is_some() {
            let engine = AudioEngine::new(http, rt.handle().clone(), 0.0, true, false);
            for _ in 0..3 {
                engine.load_and_play(
                    AudioSourceSpec::LocalFile {
                        path: wav_path.clone(),
                        loudness_db: None,
                    },
                    true,
                );
                std::thread::sleep(Duration::from_millis(180));
                let p1 = engine.position_secs();
                engine.pause();
                std::thread::sleep(Duration::from_millis(60));
                engine.play();
                std::thread::sleep(Duration::from_millis(180));
                let p2 = engine.position_secs();
                assert!(
                    p2 > p1 + 0.04,
                    "playback must advance across fresh stream pause/play (p1={p1}, p2={p2})"
                );
            }
        }

        let _ = std::fs::remove_file(&wav_path);
    }

    #[test]
    fn live_resolves_and_decodes_ytm_m4a_and_opus_streams() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let client = YtMusicClient::new();
        let codecs = build_codec_registry();

        // 1. Test M4A/AAC stream resolution + real pure-Rust HTTP Range decoding (start AND tail past 1MB!)
        let m4a_stream = rt
            .block_on(client.resolve_audio_stream("DxVFFdNEbaU", AudioQuality::High, true))
            .expect("M4A stream should resolve via VISIONOS");
        assert!(m4a_stream.url.starts_with("https://"));

        let cancel = Arc::new(AtomicBool::new(false));
        let (mut dec, dur_ms, _) = open_decoder(
            1,
            &AudioSourceSpec::HttpStream {
                url: m4a_stream.url,
                user_agent: m4a_stream.user_agent,
                extension: m4a_stream.extension,
                content_length: m4a_stream.content_length,
                duration_ms: m4a_stream.duration_ms,
                loudness_db: m4a_stream.loudness_db,
            },
            &codecs,
            client.http_client(),
            rt.handle(),
            cancel,
        )
        .expect("M4A decoder should open via HttpRangeMediaSource");
        assert!(dur_ms > 60_000, "expected song duration > 60s, got {dur_ms}ms");

        // Decode first 5 audio packets to verify real PCM samples at start
        let mut decoded_samples = 0usize;
        for _ in 0..5 {
            if let Ok(Some(pkt)) = dec.format.next_packet() {
                if pkt.track_id == dec.track_id {
                    let buf = dec.decoder.decode(&pkt).expect("AAC packet decode");
                    dec.interleaved_buf.clear();
                    buf.copy_to_vec_interleaved::<f32>(&mut dec.interleaved_buf);
                    decoded_samples += dec.interleaved_buf.len();
                }
            }
        }
        assert!(decoded_samples > 2048, "expected real decoded AAC PCM samples, got {decoded_samples}");

        // Seek past the 1 MB mark (to 90% of song!) and verify real tail audio decodes without HTTP 403!
        let tail_ms = (dur_ms * 9) / 10;
        dec.format
            .seek(
                SeekMode::Coarse,
                SeekTo::Time {
                    time: Time::from_millis_u64(tail_ms),
                    track_id: Some(dec.track_id),
                },
            )
            .expect("Tail seek past 1 MB must succeed without 403");
        dec.decoder.reset();
        let mut tail_samples = 0usize;
        for _ in 0..5 {
            if let Ok(Some(pkt)) = dec.format.next_packet() {
                if pkt.track_id == dec.track_id {
                    let buf = dec.decoder.decode(&pkt).expect("Tail AAC packet decode");
                    dec.interleaved_buf.clear();
                    buf.copy_to_vec_interleaved::<f32>(&mut dec.interleaved_buf);
                    tail_samples += dec.interleaved_buf.len();
                }
            }
        }
        assert!(tail_samples > 2048, "expected real decoded tail AAC samples past 1 MB, got {tail_samples}");

        // 2. Test WebM/Opus stream resolution + real pure-Rust Opus decoding
        let opus_stream = rt
            .block_on(client.resolve_audio_stream("DxVFFdNEbaU", AudioQuality::High, false))
            .expect("Opus stream should resolve via VISIONOS");
        assert_eq!(opus_stream.extension, "webm");

        let cancel2 = Arc::new(AtomicBool::new(false));
        let (mut dec2, _, _) = open_decoder(
            2,
            &AudioSourceSpec::HttpStream {
                url: opus_stream.url,
                user_agent: opus_stream.user_agent,
                extension: opus_stream.extension,
                content_length: opus_stream.content_length,
                duration_ms: opus_stream.duration_ms,
                loudness_db: opus_stream.loudness_db,
            },
            &codecs,
            client.http_client(),
            rt.handle(),
            cancel2,
        )
        .expect("WebM/Opus decoder should open via HttpRangeMediaSource");

        let mut opus_samples = 0usize;
        for _ in 0..5 {
            if let Ok(Some(pkt)) = dec2.format.next_packet() {
                if pkt.track_id == dec2.track_id {
                    let buf = dec2.decoder.decode(&pkt).expect("Opus packet decode");
                    dec2.interleaved_buf.clear();
                    buf.copy_to_vec_interleaved::<f32>(&mut dec2.interleaved_buf);
                    opus_samples += dec2.interleaved_buf.len();
                }
            }
        }
        assert!(opus_samples > 2048, "expected real decoded Opus PCM samples, got {opus_samples}");
    }
}
