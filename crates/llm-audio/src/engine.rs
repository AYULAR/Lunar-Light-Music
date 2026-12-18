use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use llm_core::{
    AudioSourceResolver, PlaybackSnapshot, PlaybackStatus, ResolvedAudioStream, Track,
};
use llm_storage::{CachedAudioEntry, CachedAudioMeta, DiskLruCache};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::HeapRb;
use rubato::{FftFixedInOut, Resampler};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;
use tokio::runtime::Handle;
use tokio::task::JoinHandle as TokioJoinHandle;

use crate::chunk_cache::{download_chunks_task, ChunkedMediaSource, ChunkedRangeCache};

const RING_BUFFER_SECONDS: usize = 4;
const PREBUFFER_MS: usize = 250;
const NO_SEEK_MS: u64 = u64::MAX;
const PREFETCH_TTL: Duration = Duration::from_secs(15 * 60);

struct PrefetchedStream {
    resolved: ResolvedAudioStream,
    fetched_at: Instant,
}

struct PlaybackMetrics {
    paused: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
    decode_finished: Arc<AtomicBool>,
    flush_ring: Arc<AtomicBool>,
    pending_seek_ms: Arc<AtomicU64>,
    volume_bits: Arc<AtomicU32>,
    muted: Arc<AtomicBool>,
    played_frames: Arc<AtomicU64>,
    underrun_count: Arc<AtomicU64>,
    pcm_buffered_samples: Arc<AtomicU64>,
    output_sample_rate: Arc<AtomicU64>,
    output_channels: Arc<AtomicU64>,
    decode_error: Arc<Mutex<Option<String>>>,
}

struct ActiveSession {
    session_id: u64,
    track: Track,
    codec_label: String,
    cache: Option<Arc<ChunkedRangeCache>>,
    metrics: Arc<PlaybackMetrics>,
    dl_task: Option<TokioJoinHandle<()>>,
    dec_thread: Option<JoinHandle<()>>,
    resolve_task: Option<TokioJoinHandle<()>>,
}

struct EngineState {
    next_session_id: u64,
    volume: f32,
    muted: bool,
    status: PlaybackStatus,
    current_track: Option<Track>,
    codec_label: String,
    session: Option<ActiveSession>,
}

/// Pure-Rust streaming audio engine (`symphonia` + `opus` + `cpal` + `ringbuf` + `rubato`).
pub struct AudioEngine {
    rt: Handle,
    resolver: Arc<dyn AudioSourceResolver>,
    state: Arc<Mutex<EngineState>>,
    disk_cache: Option<Arc<DiskLruCache>>,
    prefetch_cache: Arc<Mutex<HashMap<String, PrefetchedStream>>>,
    prefetch_in_flight: Arc<Mutex<HashSet<String>>>,
}

impl AudioEngine {
    pub fn new(rt: Handle, resolver: Arc<dyn AudioSourceResolver>) -> Self {
        Self::create(rt, resolver, None)
    }

    pub fn with_cache(
        rt: Handle,
        resolver: Arc<dyn AudioSourceResolver>,
        disk_cache: Arc<DiskLruCache>,
    ) -> Self {
        Self::create(rt, resolver, Some(disk_cache))
    }

    fn create(
        rt: Handle,
        resolver: Arc<dyn AudioSourceResolver>,
        disk_cache: Option<Arc<DiskLruCache>>,
    ) -> Self {
        Self {
            rt,
            resolver,
            state: Arc::new(Mutex::new(EngineState {
                next_session_id: 1,
                volume: 0.85,
                muted: false,
                status: PlaybackStatus::Idle,
                current_track: None,
                codec_label: String::new(),
                session: None,
            })),
            disk_cache,
            prefetch_cache: Arc::new(Mutex::new(HashMap::new())),
            prefetch_in_flight: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    /// Resolves a track URL in the background so it starts playing immediately when queued next.
    pub fn prefetch_track(&self, video_id: String) {
        if video_id.is_empty() {
            return;
        }
        if let Some(ref dc) = self.disk_cache {
            if dc.contains(&video_id) {
                return;
            }
        }
        {
            let mut pc = self.prefetch_cache.lock().unwrap();
            pc.retain(|_, v| v.fetched_at.elapsed() < PREFETCH_TTL);
            if pc.contains_key(&video_id) {
                return;
            }
        }
        {
            let mut inflight = self.prefetch_in_flight.lock().unwrap();
            if !inflight.insert(video_id.clone()) {
                return;
            }
        }

        let resolver = Arc::clone(&self.resolver);
        let prefetch_cache = Arc::clone(&self.prefetch_cache);
        let prefetch_in_flight = Arc::clone(&self.prefetch_in_flight);

        self.rt.spawn(async move {
            let vid = video_id.clone();
            let resolved = Self::resolve_with_fallback(&resolver, &vid).await;
            if let Ok(stream) = resolved {
                let mut pc = prefetch_cache.lock().unwrap();
                pc.insert(
                    video_id.clone(),
                    PrefetchedStream {
                        resolved: stream,
                        fetched_at: Instant::now(),
                    },
                );
            }
            prefetch_in_flight.lock().unwrap().remove(&video_id);
        });
    }

    async fn resolve_with_fallback(
        resolver: &Arc<dyn AudioSourceResolver>,
        video_id: &str,
    ) -> Result<ResolvedAudioStream, String> {
        let opus_res = {
            let res_clone = Arc::clone(resolver);
            let vid = video_id.to_string();
            tokio::task::spawn_blocking(move || res_clone.resolve(&vid, false)).await
        };
        match opus_res {
            Ok(Ok(stream)) => Ok(stream),
            Ok(Err(opus_err)) => {
                let res_clone = Arc::clone(resolver);
                let vid = video_id.to_string();
                match tokio::task::spawn_blocking(move || res_clone.resolve(&vid, true)).await {
                    Ok(Ok(aac_stream)) => Ok(aac_stream),
                    Ok(Err(aac_err)) => {
                        Err(format!("URL resolve failed: {} / AAC fallback: {}", opus_err, aac_err))
                    }
                    Err(e) => Err(format!("Resolver task panicked: {}", e)),
                }
            }
            Err(e) => Err(format!("Resolver task panicked: {}", e)),
        }
    }

    /// Resolves and plays a track asynchronously, using disk LRU cache or prefetch cache when available.
    pub fn play_track(&self, track: Track) {
        let session_id = self.begin_loading_session(track.clone());

        // 1. Check disk LRU cache first for instant playback (< 0.2s)
        if let Some(ref dc) = self.disk_cache {
            if let Some(entry) = dc.get(&track.id) {
                Self::start_cached_file_session(&self.state, session_id, track, entry);
                return;
            }
        }

        // 2. Check in-memory URL prefetch cache
        let prefetched = {
            let mut pc = self.prefetch_cache.lock().unwrap();
            pc.retain(|_, v| v.fetched_at.elapsed() < PREFETCH_TTL);
            pc.remove(&track.id).map(|p| p.resolved)
        };
        if let Some(resolved) = prefetched {
            Self::start_resolved_session(
                &self.state,
                &self.rt,
                session_id,
                track,
                resolved,
                self.disk_cache.clone(),
            );
            return;
        }

        // 3. Cold resolve via yt-dlp (Opus -> AAC fallback)
        let resolver = Arc::clone(&self.resolver);
        let state_arc = Arc::clone(&self.state);
        let rt = self.rt.clone();
        let disk_cache = self.disk_cache.clone();

        let task = self.rt.spawn(async move {
            let resolved = match Self::resolve_with_fallback(&resolver, &track.id).await {
                Ok(stream) => stream,
                Err(err) => {
                    Self::set_session_error(&state_arc, session_id, err);
                    return;
                }
            };

            Self::start_resolved_session(
                &state_arc,
                &rt,
                session_id,
                track,
                resolved,
                disk_cache,
            );
        });

        let mut st = self.state.lock().unwrap();
        if let Some(ref mut sess) = st.session {
            if sess.session_id == session_id {
                sess.resolve_task = Some(task);
            }
        }
    }

    fn start_cached_file_session(
        state_arc: &Arc<Mutex<EngineState>>,
        session_id: u64,
        track: Track,
        entry: CachedAudioEntry,
    ) {
        let codec_label = format!("{} • cache", entry.meta.codec_label);
        let metrics = {
            let mut st = state_arc.lock().unwrap();
            let metrics = {
                let Some(ref mut sess) = st.session else {
                    return;
                };
                if sess.session_id != session_id {
                    return;
                }
                sess.codec_label = codec_label.clone();
                Arc::clone(&sess.metrics)
            };
            st.codec_label = codec_label;
            st.status = if metrics.paused.load(Ordering::Relaxed) {
                PlaybackStatus::Paused
            } else {
                PlaybackStatus::Playing
            };
            metrics
        };

        let dec_metrics = Arc::clone(&metrics);
        let state_for_dec = Arc::clone(state_arc);
        let ext_hint = entry.meta.ext_hint.clone();
        let is_opus = entry.meta.is_opus;
        let path = entry.path.clone();

        let dec_thread = std::thread::spawn(move || {
            let file = match std::fs::File::open(&path) {
                Ok(f) => f,
                Err(e) => {
                    let msg = format!("Failed to open cached audio {:?}: {}", path, e);
                    *dec_metrics.decode_error.lock().unwrap() = Some(msg.clone());
                    Self::set_session_error(&state_for_dec, session_id, msg);
                    dec_metrics.decode_finished.store(true, Ordering::Relaxed);
                    return;
                }
            };

            decode_and_play(file, &ext_hint, is_opus, Arc::clone(&dec_metrics));

            if let Some(err) = dec_metrics.decode_error.lock().unwrap().clone() {
                if !dec_metrics.quit.load(Ordering::Relaxed) {
                    Self::set_session_error(&state_for_dec, session_id, err);
                }
            } else if !dec_metrics.quit.load(Ordering::Relaxed) {
                let mut st = state_for_dec.lock().unwrap();
                if st.session.as_ref().map(|s| s.session_id) == Some(session_id) {
                    st.status = PlaybackStatus::Ended;
                }
            }
        });

        let mut st = state_arc.lock().unwrap();
        if let Some(ref mut sess) = st.session {
            if sess.session_id == session_id {
                sess.track = track;
                sess.dec_thread = Some(dec_thread);
            }
        }
    }

    fn begin_loading_session(&self, track: Track) -> u64 {
        let mut st = self.state.lock().unwrap();
        Self::stop_active_locked(&mut st);

        let session_id = st.next_session_id;
        st.next_session_id += 1;

        let metrics = Arc::new(PlaybackMetrics {
            paused: Arc::new(AtomicBool::new(false)),
            quit: Arc::new(AtomicBool::new(false)),
            decode_finished: Arc::new(AtomicBool::new(false)),
            flush_ring: Arc::new(AtomicBool::new(false)),
            pending_seek_ms: Arc::new(AtomicU64::new(NO_SEEK_MS)),
            volume_bits: Arc::new(AtomicU32::new(st.volume.to_bits())),
            muted: Arc::new(AtomicBool::new(st.muted)),
            played_frames: Arc::new(AtomicU64::new(0)),
            underrun_count: Arc::new(AtomicU64::new(0)),
            pcm_buffered_samples: Arc::new(AtomicU64::new(0)),
            output_sample_rate: Arc::new(AtomicU64::new(48000)),
            output_channels: Arc::new(AtomicU64::new(2)),
            decode_error: Arc::new(Mutex::new(None)),
        });

        st.status = PlaybackStatus::Loading;
        st.current_track = Some(track.clone());
        st.codec_label = "Resolving...".to_string();
        st.session = Some(ActiveSession {
            session_id,
            track,
            codec_label: String::new(),
            cache: None,
            metrics,
            dl_task: None,
            dec_thread: None,
            resolve_task: None,
        });
        session_id
    }

    fn set_session_error(state_arc: &Arc<Mutex<EngineState>>, session_id: u64, err: String) {
        let mut st = state_arc.lock().unwrap();
        if st.session.as_ref().map(|s| s.session_id) == Some(session_id) {
            st.status = PlaybackStatus::Error(err);
        }
    }

    fn start_resolved_session(
        state_arc: &Arc<Mutex<EngineState>>,
        rt: &Handle,
        session_id: u64,
        track: Track,
        resolved: ResolvedAudioStream,
        disk_cache: Option<Arc<DiskLruCache>>,
    ) {
        let mut headers = HeaderMap::new();
        for (k, v) in &resolved.headers {
            if let (Ok(name), Ok(val)) = (
                HeaderName::from_bytes(k.as_bytes()),
                HeaderValue::from_str(v),
            ) {
                headers.insert(name, val);
            }
        }

        let http = match reqwest::Client::builder()
            .default_headers(headers)
            .timeout(Duration::from_secs(30))
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                Self::set_session_error(
                    state_arc,
                    session_id,
                    format!("Failed to build HTTP client: {}", e),
                );
                return;
            }
        };

        let metrics = {
            let mut st = state_arc.lock().unwrap();
            let metrics = {
                let Some(ref mut sess) = st.session else {
                    return;
                };
                if sess.session_id != session_id {
                    return;
                }
                sess.codec_label = resolved.codec_label.clone();
                Arc::clone(&sess.metrics)
            };
            st.codec_label = resolved.codec_label.clone();
            metrics
        };

        let cache = Arc::new(ChunkedRangeCache::new(resolved.size));
        let dl_shared = Arc::clone(&cache.shared);
        let dl_notify = Arc::clone(&cache.notify);
        let dl_url = resolved.url.clone();
        let cache_for_dl = Arc::clone(&cache);
        let track_id_for_cache = track.id.clone();
        let meta_for_cache = CachedAudioMeta {
            codec_label: resolved.codec_label.clone(),
            is_opus: resolved.is_opus,
            ext_hint: resolved.ext_hint.clone(),
            size: 0,
            last_accessed_ms: 0,
        };

        let dl_task = rt.spawn(async move {
            download_chunks_task(http, dl_url, dl_shared, dl_notify).await;
            if let Some(dc) = disk_cache {
                if let Some(bytes) = cache_for_dl.assemble_complete_bytes() {
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = dc.put(&track_id_for_cache, &bytes, meta_for_cache);
                    })
                    .await;
                }
            }
        });

        let dec_cache = Arc::clone(&cache);
        let dec_metrics = Arc::clone(&metrics);
        let ext_hint = resolved.ext_hint.clone();
        let is_opus = resolved.is_opus;
        let state_for_dec = Arc::clone(state_arc);

        let dec_thread = std::thread::spawn(move || {
            if let Err(e) = dec_cache.wait_for_initial_chunk() {
                if !dec_metrics.quit.load(Ordering::Relaxed) {
                    *dec_metrics.decode_error.lock().unwrap() = Some(e.clone());
                    Self::set_session_error(&state_for_dec, session_id, e);
                }
                dec_metrics.decode_finished.store(true, Ordering::Relaxed);
                return;
            }

            {
                let mut st = state_for_dec.lock().unwrap();
                if st.session.as_ref().map(|s| s.session_id) == Some(session_id)
                    && matches!(st.status, PlaybackStatus::Loading)
                {
                    st.status = if dec_metrics.paused.load(Ordering::Relaxed) {
                        PlaybackStatus::Paused
                    } else {
                        PlaybackStatus::Playing
                    };
                }
            }

            let source = ChunkedMediaSource::new(
                Arc::clone(&dec_cache.shared),
                Arc::clone(&dec_cache.notify),
            );
            decode_and_play(source, &ext_hint, is_opus, Arc::clone(&dec_metrics));

            if let Some(err) = dec_metrics.decode_error.lock().unwrap().clone() {
                if !dec_metrics.quit.load(Ordering::Relaxed) {
                    Self::set_session_error(&state_for_dec, session_id, err);
                }
            } else if !dec_metrics.quit.load(Ordering::Relaxed) {
                let mut st = state_for_dec.lock().unwrap();
                if st.session.as_ref().map(|s| s.session_id) == Some(session_id) {
                    st.status = PlaybackStatus::Ended;
                }
            }
        });

        let mut st = state_arc.lock().unwrap();
        if let Some(ref mut sess) = st.session {
            if sess.session_id == session_id {
                sess.track = track;
                sess.cache = Some(cache);
                sess.dl_task = Some(dl_task);
                sess.dec_thread = Some(dec_thread);
            } else {
                dl_task.abort();
                cache.cancel();
            }
        } else {
            dl_task.abort();
            cache.cancel();
        }
    }

    fn stop_active_locked(st: &mut EngineState) {
        if let Some(mut sess) = st.session.take() {
            sess.metrics.quit.store(true, Ordering::Release);
            if let Some(ref cache) = sess.cache {
                cache.cancel();
            }
            if let Some(handle) = sess.resolve_task.take() {
                handle.abort();
            }
            if let Some(handle) = sess.dl_task.take() {
                handle.abort();
            }
            if let Some(thread) = sess.dec_thread.take() {
                // Join in a detached thread so UI thread never blocks on audio teardown
                std::thread::spawn(move || {
                    let _ = thread.join();
                });
            }
        }
    }

    pub fn play_or_pause(&self) {
        let mut st = self.state.lock().unwrap();
        let Some(ref sess) = st.session else {
            return;
        };
        let was_paused = sess.metrics.paused.load(Ordering::Relaxed);
        let now_paused = !was_paused;
        sess.metrics.paused.store(now_paused, Ordering::Relaxed);
        if !matches!(st.status, PlaybackStatus::Loading | PlaybackStatus::Error(_)) {
            st.status = if now_paused {
                PlaybackStatus::Paused
            } else {
                PlaybackStatus::Playing
            };
        }
    }

    pub fn set_paused(&self, paused: bool) {
        let mut st = self.state.lock().unwrap();
        let Some(ref sess) = st.session else {
            return;
        };
        sess.metrics.paused.store(paused, Ordering::Relaxed);
        if !matches!(st.status, PlaybackStatus::Loading | PlaybackStatus::Error(_)) {
            st.status = if paused {
                PlaybackStatus::Paused
            } else {
                PlaybackStatus::Playing
            };
        }
    }

    pub fn seek(&self, target_secs: f64) {
        let st = self.state.lock().unwrap();
        if let Some(ref sess) = st.session {
            let ms = (target_secs.max(0.0) * 1000.0).round() as u64;
            sess.metrics.pending_seek_ms.store(ms, Ordering::Release);
        }
    }

    pub fn set_volume(&self, volume: f32) {
        let clamped = volume.clamp(0.0, 1.0);
        let mut st = self.state.lock().unwrap();
        st.volume = clamped;
        if let Some(ref sess) = st.session {
            sess.metrics
                .volume_bits
                .store(clamped.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn toggle_mute(&self) {
        let mut st = self.state.lock().unwrap();
        st.muted = !st.muted;
        let muted = st.muted;
        if let Some(ref sess) = st.session {
            sess.metrics.muted.store(muted, Ordering::Relaxed);
        }
    }

    pub fn stop(&self) {
        let mut st = self.state.lock().unwrap();
        Self::stop_active_locked(&mut st);
        st.status = PlaybackStatus::Idle;
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        let st = self.state.lock().unwrap();
        let duration_secs = st
            .current_track
            .as_ref()
            .and_then(|t| t.duration_secs)
            .unwrap_or(0) as f64;

        let (position_secs, buffered_secs, underrun_count, downloaded_bytes, total_bytes) =
            if let Some(ref sess) = st.session {
                let out_rate = sess.metrics.output_sample_rate.load(Ordering::Relaxed).max(1);
                let out_ch = sess.metrics.output_channels.load(Ordering::Relaxed).max(1);
                let pos = sess.metrics.played_frames.load(Ordering::Relaxed) as f64 / out_rate as f64;
                let buf = sess.metrics.pcm_buffered_samples.load(Ordering::Relaxed) as f64
                    / (out_rate * out_ch) as f64;
                let underruns = sess.metrics.underrun_count.load(Ordering::Relaxed);
                let (dl, tot, _) = sess
                    .cache
                    .as_ref()
                    .map(|c| c.stats())
                    .unwrap_or((0, None, None));
                (pos, buf, underruns, dl, tot)
            } else {
                (0.0, 0.0, 0, 0, None)
            };

        PlaybackSnapshot {
            status: st.status.clone(),
            current_track: st.current_track.clone(),
            position_secs,
            duration_secs,
            volume: st.volume,
            muted: st.muted,
            codec_label: st.codec_label.clone(),
            buffered_secs,
            underrun_count,
            downloaded_bytes,
            total_bytes,
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        let mut st = self.state.lock().unwrap();
        Self::stop_active_locked(&mut st);
    }
}

fn pick_cpal_config(
    device: &cpal::Device,
    desired_rate: u32,
    desired_channels: u16,
) -> Result<(StreamConfig, SampleFormat, bool), String> {
    if let Ok(configs) = device.supported_output_configs() {
        let mut best_exact: Option<(StreamConfig, SampleFormat)> = None;
        for range in configs {
            if range.channels() == desired_channels
                && range.min_sample_rate().0 <= desired_rate
                && range.max_sample_rate().0 >= desired_rate
            {
                let fmt = range.sample_format();
                let cfg = range.with_sample_rate(cpal::SampleRate(desired_rate)).config();
                if fmt == SampleFormat::F32 {
                    return Ok((cfg, fmt, false));
                }
                if best_exact.is_none() && matches!(fmt, SampleFormat::I16 | SampleFormat::U16) {
                    best_exact = Some((cfg, fmt));
                }
            }
        }
        if let Some((cfg, fmt)) = best_exact {
            return Ok((cfg, fmt, false));
        }
    }

    let def = device
        .default_output_config()
        .map_err(|e| format!("default_output_config failed: {}", e))?;
    let fmt = def.sample_format();
    let cfg = def.config();
    let needs_resample = cfg.sample_rate.0 != desired_rate;
    Ok((cfg, fmt, needs_resample))
}

fn build_cpal_stream<T: cpal::SizedSample + cpal::FromSample<f32>>(
    device: &cpal::Device,
    config: &StreamConfig,
    mut cons: ringbuf::HeapCons<f32>,
    metrics: &PlaybackMetrics,
    channels: usize,
) -> Result<cpal::Stream, String> {
    let paused = Arc::clone(&metrics.paused);
    let decode_finished = Arc::clone(&metrics.decode_finished);
    let flush_ring = Arc::clone(&metrics.flush_ring);
    let volume_bits = Arc::clone(&metrics.volume_bits);
    let muted = Arc::clone(&metrics.muted);
    let played_frames = Arc::clone(&metrics.played_frames);
    let underrun_count = Arc::clone(&metrics.underrun_count);
    let pcm_buffered_samples = Arc::clone(&metrics.pcm_buffered_samples);

    let stream = device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                if flush_ring.swap(false, Ordering::AcqRel) {
                    let avail = cons.occupied_len();
                    if avail > 0 {
                        cons.skip(avail);
                    }
                    for s in data.iter_mut() {
                        *s = T::from_sample(0.0);
                    }
                    pcm_buffered_samples.store(0, Ordering::Relaxed);
                    return;
                }

                if paused.load(Ordering::Relaxed) {
                    for s in data.iter_mut() {
                        *s = T::from_sample(0.0);
                    }
                    pcm_buffered_samples.store(cons.occupied_len() as u64, Ordering::Relaxed);
                    return;
                }

                let gain = if muted.load(Ordering::Relaxed) {
                    0.0
                } else {
                    f32::from_bits(volume_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0)
                };

                let mut had_underrun = false;
                let mut frames_written = 0u64;

                for chunk in data.chunks_mut(channels) {
                    if cons.occupied_len() >= channels {
                        for sample_out in chunk.iter_mut() {
                            let v = cons.try_pop().unwrap_or(0.0) * gain;
                            *sample_out = T::from_sample(v);
                        }
                        frames_written += 1;
                    } else {
                        for sample_out in chunk.iter_mut() {
                            *sample_out = T::from_sample(0.0);
                        }
                        if !decode_finished.load(Ordering::Relaxed) {
                            had_underrun = true;
                        }
                    }
                }

                if had_underrun {
                    underrun_count.fetch_add(1, Ordering::Relaxed);
                }
                if frames_written > 0 {
                    played_frames.fetch_add(frames_written, Ordering::Relaxed);
                }
                pcm_buffered_samples.store(cons.occupied_len() as u64, Ordering::Relaxed);
            },
            move |err| {
                eprintln!("cpal stream error: {}", err);
            },
            None,
        )
        .map_err(|e| format!("build_output_stream failed: {}", e))?;

    // Do NOT call stream.play() yet; decode loop will start playback once prebuffer is filled.
    Ok(stream)
}

fn push_interleaved_samples(
    prod: &mut ringbuf::HeapProd<f32>,
    samples: &[f32],
    metrics: &PlaybackMetrics,
    stream: &cpal::Stream,
    stream_started: &mut bool,
    prebuffer_target_samples: usize,
) {
    let mut idx = 0;
    while idx < samples.len() {
        if metrics.quit.load(Ordering::Relaxed)
            || metrics.pending_seek_ms.load(Ordering::Relaxed) != NO_SEEK_MS
        {
            return;
        }
        let pushed = prod.push_slice(&samples[idx..]);
        idx += pushed;
        let occupied = prod.occupied_len();
        metrics
            .pcm_buffered_samples
            .store(occupied as u64, Ordering::Relaxed);

        if !*stream_started && occupied >= prebuffer_target_samples {
            if let Err(e) = stream.play() {
                *metrics.decode_error.lock().unwrap() =
                    Some(format!("cpal stream.play() failed: {}", e));
                metrics.quit.store(true, Ordering::Relaxed);
                return;
            }
            *stream_started = true;
        }

        if idx < samples.len() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn decode_and_play<M: MediaSource + 'static>(
    source: M,
    ext_hint: &str,
    is_opus: bool,
    metrics: Arc<PlaybackMetrics>,
) {
    let mss = MediaSourceStream::new(Box::new(source), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(ext_hint);

    let probed = match symphonia::default::get_probe().format(
        &hint,
        mss,
        &FormatOptions::default(),
        &MetadataOptions::default(),
    ) {
        Ok(p) => p,
        Err(e) => {
            *metrics.decode_error.lock().unwrap() = Some(format!("Probe error: {}", e));
            metrics.decode_finished.store(true, Ordering::Relaxed);
            return;
        }
    };

    let mut format = probed.format;
    let track = match format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
    {
        Some(t) => t.clone(),
        None => {
            *metrics.decode_error.lock().unwrap() =
                Some("No supported audio track found".to_string());
            metrics.decode_finished.store(true, Ordering::Relaxed);
            return;
        }
    };

    let track_id = track.id;
    let time_base = track.codec_params.time_base;
    let source_rate = track
        .codec_params
        .sample_rate
        .unwrap_or(if is_opus { 48000 } else { 44100 });
    let source_channels = track
        .codec_params
        .channels
        .map(|c| c.count())
        .unwrap_or(2)
        .min(2);

    let host = cpal::default_host();
    let device = match host.default_output_device() {
        Some(d) => d,
        None => {
            *metrics.decode_error.lock().unwrap() =
                Some("No default audio output device found".to_string());
            metrics.decode_finished.store(true, Ordering::Relaxed);
            return;
        }
    };

    let (cfg, sample_format, _needs_resample) =
        match pick_cpal_config(&device, source_rate, source_channels as u16) {
            Ok(res) => res,
            Err(e) => {
                *metrics.decode_error.lock().unwrap() = Some(e);
                metrics.decode_finished.store(true, Ordering::Relaxed);
                return;
            }
        };

    let out_rate = cfg.sample_rate.0;
    let out_channels = cfg.channels as usize;
    metrics
        .output_sample_rate
        .store(out_rate as u64, Ordering::Relaxed);
    metrics
        .output_channels
        .store(out_channels as u64, Ordering::Relaxed);

    let rb_cap = out_rate as usize * out_channels * RING_BUFFER_SECONDS;
    let rb = HeapRb::<f32>::new(rb_cap);
    let (mut prod, cons) = rb.split();

    let stream = match sample_format {
        SampleFormat::F32 => {
            build_cpal_stream::<f32>(&device, &cfg, cons, &metrics, out_channels)
        }
        SampleFormat::I16 => {
            build_cpal_stream::<i16>(&device, &cfg, cons, &metrics, out_channels)
        }
        SampleFormat::U16 => {
            build_cpal_stream::<u16>(&device, &cfg, cons, &metrics, out_channels)
        }
        other => Err(format!("Unsupported cpal sample format: {:?}", other)),
    };

    let stream = match stream {
        Ok(s) => s,
        Err(e) => {
            *metrics.decode_error.lock().unwrap() = Some(e);
            metrics.decode_finished.store(true, Ordering::Relaxed);
            return;
        }
    };

    let mut resampler = if out_rate != source_rate {
        match FftFixedInOut::<f32>::new(source_rate as usize, out_rate as usize, 1024, out_channels)
        {
            Ok(r) => Some(r),
            Err(e) => {
                *metrics.decode_error.lock().unwrap() =
                    Some(format!("Resampler init error: {}", e));
                metrics.decode_finished.store(true, Ordering::Relaxed);
                return;
            }
        }
    } else {
        None
    };

    let opus_channels = if source_channels == 1 {
        opus::Channels::Mono
    } else {
        opus::Channels::Stereo
    };

    let mut opus_decoder = if is_opus {
        match opus::Decoder::new(source_rate, opus_channels) {
            Ok(d) => Some(d),
            Err(e) => {
                *metrics.decode_error.lock().unwrap() =
                    Some(format!("Opus decoder init error: {}", e));
                metrics.decode_finished.store(true, Ordering::Relaxed);
                return;
            }
        }
    } else {
        None
    };

    let mut symphonia_decoder = if !is_opus {
        match symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())
        {
            Ok(d) => Some(d),
            Err(e) => {
                *metrics.decode_error.lock().unwrap() =
                    Some(format!("Symphonia AAC decoder init error: {}", e));
                metrics.decode_finished.store(true, Ordering::Relaxed);
                return;
            }
        }
    } else {
        None
    };

    let mut opus_pcm = vec![0.0f32; 5760 * source_channels];
    let mut sample_buf: Option<SampleBuffer<f32>> = None;
    let mut resample_in: Vec<Vec<f32>> = vec![Vec::new(); out_channels];
    let mut interleaved_out = Vec::new();

    let prebuffer_target_samples = (out_rate as usize * out_channels * PREBUFFER_MS) / 1000;
    let mut stream_started = false;

    'decode_loop: loop {
        if metrics.quit.load(Ordering::Relaxed) {
            break;
        }

        let seek_ms = metrics.pending_seek_ms.swap(NO_SEEK_MS, Ordering::AcqRel);
        if seek_ms != NO_SEEK_MS {
            let target_secs = seek_ms as f64 / 1000.0;
            let seek_to = SeekTo::Time {
                time: Time::from(target_secs),
                track_id: Some(track_id),
            };
            match format.seek(SeekMode::Coarse, seek_to) {
                Ok(seeked_to) => {
                    let actual_secs = time_base
                        .map(|tb| {
                            let t = tb.calc_time(seeked_to.actual_ts);
                            t.seconds as f64 + t.frac
                        })
                        .unwrap_or(target_secs);
                    metrics
                        .played_frames
                        .store((actual_secs * out_rate as f64) as u64, Ordering::Relaxed);
                    metrics.flush_ring.store(true, Ordering::Release);
                    for v in &mut resample_in {
                        v.clear();
                    }
                    if is_opus {
                        if let Ok(new_dec) = opus::Decoder::new(source_rate, opus_channels) {
                            opus_decoder = Some(new_dec);
                        }
                    } else if let Some(ref mut dec) = symphonia_decoder {
                        dec.reset();
                    }
                }
                Err(e) => {
                    eprintln!("Seek failed: {}", e);
                }
            }
        }

        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(ref e)) if e.kind() == io::ErrorKind::UnexpectedEof => {
                if !stream_started {
                    let _ = stream.play();
                    stream_started = true;
                }
                metrics.decode_finished.store(true, Ordering::Relaxed);
                // Wait for ring buffer to drain, or wake if user seeks back
                while !metrics.quit.load(Ordering::Relaxed)
                    && metrics.pcm_buffered_samples.load(Ordering::Relaxed) > 0
                {
                    if metrics.pending_seek_ms.load(Ordering::Relaxed) != NO_SEEK_MS {
                        metrics.decode_finished.store(false, Ordering::Relaxed);
                        continue 'decode_loop;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                continue;
            }
            Err(e) => {
                if !metrics.quit.load(Ordering::Relaxed) {
                    *metrics.decode_error.lock().unwrap() =
                        Some(format!("Packet read error: {}", e));
                }
                break;
            }
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded_interleaved: &[f32] = if let Some(ref mut dec) = opus_decoder {
            match dec.decode_float(&packet.data, &mut opus_pcm, false) {
                Ok(frames) => &opus_pcm[..frames * source_channels],
                Err(e) => {
                    *metrics.decode_error.lock().unwrap() =
                        Some(format!("Opus decode error: {}", e));
                    break;
                }
            }
        } else if let Some(ref mut dec) = symphonia_decoder {
            match dec.decode(&packet) {
                Ok(audio_buf) => {
                    let spec = *audio_buf.spec();
                    let capacity = audio_buf.capacity() as u64;
                    let sbuf = sample_buf.get_or_insert_with(|| SampleBuffer::new(capacity, spec));
                    sbuf.copy_interleaved_ref(audio_buf);
                    sbuf.samples()
                }
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(e) => {
                    *metrics.decode_error.lock().unwrap() =
                        Some(format!("AAC decode error: {}", e));
                    break;
                }
            }
        } else {
            break;
        };

        let frames_in = decoded_interleaved.len() / source_channels;
        if let Some(ref mut rs) = resampler {
            for f in 0..frames_in {
                for ch in 0..out_channels {
                    let src_ch = ch.min(source_channels - 1);
                    resample_in[ch].push(decoded_interleaved[f * source_channels + src_ch]);
                }
            }
            let needed = rs.input_frames_next();
            while resample_in[0].len() >= needed {
                let chunk_refs: Vec<&[f32]> =
                    resample_in.iter().map(|v| &v[..needed]).collect();
                match rs.process(&chunk_refs, None) {
                    Ok(out_planar) => {
                        for v in &mut resample_in {
                            v.drain(..needed);
                        }
                        let out_frames = out_planar[0].len();
                        interleaved_out.clear();
                        interleaved_out.reserve(out_frames * out_channels);
                        for f in 0..out_frames {
                            for ch in 0..out_channels {
                                interleaved_out.push(out_planar[ch][f]);
                            }
                        }
                        push_interleaved_samples(
                            &mut prod,
                            &interleaved_out,
                            &metrics,
                            &stream,
                            &mut stream_started,
                            prebuffer_target_samples,
                        );
                    }
                    Err(e) => {
                        *metrics.decode_error.lock().unwrap() =
                            Some(format!("Resample error: {}", e));
                        break 'decode_loop;
                    }
                }
            }
        } else if source_channels == out_channels {
            push_interleaved_samples(
                &mut prod,
                decoded_interleaved,
                &metrics,
                &stream,
                &mut stream_started,
                prebuffer_target_samples,
            );
        } else {
            interleaved_out.clear();
            interleaved_out.reserve(frames_in * out_channels);
            for f in 0..frames_in {
                for ch in 0..out_channels {
                    let src_ch = ch.min(source_channels - 1);
                    interleaved_out.push(decoded_interleaved[f * source_channels + src_ch]);
                }
            }
            push_interleaved_samples(
                &mut prod,
                &interleaved_out,
                &metrics,
                &stream,
                &mut stream_started,
                prebuffer_target_samples,
            );
        }
    }

    if !stream_started {
        let _ = stream.play();
    }
    metrics.decode_finished.store(true, Ordering::Relaxed);
}
