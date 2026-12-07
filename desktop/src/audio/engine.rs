use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::num::{NonZeroU16, NonZeroU32};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait};
use crossbeam_channel::Sender as CbSender;
use rodio::mixer::Mixer;
use rodio::stream::{supported_output_configs, DeviceSinkBuilder, MixerDeviceSink};
use rodio::Player;

use crate::api::SoundCloudClient;
use crate::audio::cache::{
    get_live, is_stream_waiting, register_live, AudioCache, DiskStreamSink, GrowingReader,
    LiveDownload, PROBE_READ_STALL_LIMIT, STEADY_READ_STALL_LIMIT,
};
use crate::audio::decode::{
    build_cached_source, create_player_from_reader_with_format, is_ogg_opus, BuiltPlayer,
};
use crate::audio::eq::{EqParams, Gains};
use crate::audio::headless::BgAction;
use crate::models::{AppEvent, StreamQuality};
// [audio] gapless / crossfade / sleep timer / DSP settings
use crate::audio::dsp::crossfade_gain;
use crate::audio::gapless::{
    near_transition, plan_smart_transition, NextProvider, NextState, NextTrackHint, PreparedNext,
    TransitionStep, AUTO_ADVANCE_TTL_SECS, CROSSFADE_TICK_MS, FORMAT_SWITCH_FADE_SECS,
    NEAR_END_TICK_MS,
};
use crate::audio::sleep_timer::{SleepAction, SleepMode, SleepStatus, SleepTimer, SLEEP_FADE_SECS};
use crate::audio::smart_crossfade::{
    analyze_file_intro_skip, analyze_file_outro_trim, effective_end_secs, BassDuckControl,
    MIN_TRACK_DURATION_SECS, SMART_OUTRO_MIN_TRIM_SECS,
};
use crate::config::AppConfig;

const STREAM_START_BYTES: u64 = 128 * 1024;
const STREAM_SEEK_START_BYTES: u64 = 72 * 1024;
const STREAM_RETRY_STEP_BYTES: u64 = 96 * 1024;
const SEEK_COALESCE_MS: u64 = 25;
const DEVICE_RETRY_MIN_MS: u64 = 400;
const DEVICE_RETRY_MAX_MS: u64 = 16_000;
const DEVICE_UNPLUGGED_POLL_MS: u64 = 2_000;
const DEVICE_INIT_WAIT_MS: u64 = 1_100;
const WATCHER_INTERVAL_MS: u64 = 450;
const WATCHER_IDLE_INTERVAL_MS: u64 = 1_500;
const STALL_THRESHOLD_MS: u64 = 3_200;
const STALL_COOLDOWN_MS: u64 = 8_000;
const ENDED_SUPPRESS_MS: u64 = 1_400;
const NO_OUTPUT_DEVICE_ERR: &str =
    "No audio output device available — check speakers or headphones";

enum AudioThreadCmd {
    Reconnect,
    SwitchDevice(Option<String>),
}

#[derive(Debug, Clone, Default)]
pub struct PlaybackSnapshot {
    pub has_track: bool,
    pub is_playing: bool,
    pub position_secs: f64,
    pub duration_secs: f64,
}

pub struct PlayTrackRequest {
    pub track_id: u64,
    pub duration_hint_ms: u64,
    pub prefer_hq: bool,
    pub cache_limit_mb: u64,
}

#[derive(Clone)]
struct ActiveSource {
    track_id: u64,
    cached_path: Option<PathBuf>,
    duration_secs: f64,
    base_offset_secs: f64,
    last_wall_pos_secs: f64,
    prefer_hq: bool,
    cache_limit_mb: u64,
    client: Option<SoundCloudClient>,
    live: Option<Arc<LiveDownload>>,
    outro_trim_secs: f64,
    outro_analyzed: bool,
}

// [audio]
struct CrossfadeRamp {
    outgoing: Player,
    outgoing_bass_duck: Arc<BassDuckControl>,
    started_at: Instant,
    duration_secs: f64,
}

struct AutoAdvanced {
    track_id: u64,
    generation: u64,
    quality: StreamQuality,
    at: Instant,
}

#[derive(Default)]
struct TransitionState {
    next: NextState,
    active_format: Option<(u16, u32)>,
    active_bass_duck: Option<Arc<BassDuckControl>>,
    crossfade: Option<CrossfadeRamp>,
    auto_advanced: Option<AutoAdvanced>,
}

fn lock_unpoisoned<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Computes updated song position given wall-clock playback elapsed delta and active playback speed.
pub fn advance_song_position(
    cur_song_secs: f64,
    last_wall_secs: f64,
    new_wall_secs: f64,
    speed: f32,
) -> f64 {
    let delta_wall = (new_wall_secs - last_wall_secs).max(0.0);
    (cur_song_secs + delta_wall * f64::from(speed.max(0.01))).max(0.0)
}

/// Detects cached 30-second preview snippets masquerading as full tracks when the full length is known.
pub fn is_poisoned_preview_cache(
    fallback_duration_secs: f64,
    decoded_duration_secs: Option<f64>,
) -> bool {
    fallback_duration_secs >= 50.0
        && decoded_duration_secs.is_some_and(|d| d > 0.0 && d <= 34.0)
}

/// Lists available OS audio output device names for the Settings device selector.
pub fn list_output_devices() -> Vec<String> {
    let host = cpal::default_host();
    let Ok(devices) = host.output_devices() else {
        return Vec::new();
    };
    let mut names = BTreeSet::new();
    for dev in devices {
        if let Ok(desc) = dev.description() {
            let name = desc.name().trim().to_string();
            if !name.is_empty() {
                names.insert(name);
            }
        }
    }
    names.into_iter().collect()
}

/// Streaming low-RAM audio engine backed by `rodio` + `cpal` + lock-free 10-band EQ.
///
/// Architectural guarantees:
/// - Never calls `rodio::Player::try_seek()` (eliminating the real-time audio callback deadlock);
///   all seeks decode/position synchronously on `spawn_blocking` *before* `Player::append`.
/// - Never holds `self.player` Mutex across blocking I/O or waits.
/// - Drops stale WASAPI sinks asynchronously and auto-recovers output streams with backoff.
#[derive(Clone)]
pub struct AudioEngine {
    rt: tokio::runtime::Handle,
    player: Arc<Mutex<Option<Player>>>,
    mixer: Arc<Mutex<Mixer>>,
    volume: Arc<Mutex<f32>>,
    speed: Arc<Mutex<f32>>,
    selected_device: Arc<Mutex<Option<String>>>,
    eq_params: Arc<EqParams>,
    active: Arc<Mutex<Option<ActiveSource>>>,
    position_secs: Arc<Mutex<f64>>,
    pending_seek: Arc<Mutex<Option<(u64, Instant)>>>,
    has_track: Arc<AtomicBool>,
    snap_has_track: Arc<AtomicBool>,
    snap_is_playing: Arc<AtomicBool>,
    snap_pos_bits: Arc<AtomicU64>,
    snap_dur_bits: Arc<AtomicU64>,
    ended_notified: Arc<AtomicBool>,
    suppress_ended_until_ms: Arc<AtomicU64>,
    device_ready: Arc<AtomicBool>,
    device_error: Arc<AtomicBool>,
    device_reconnected: Arc<AtomicBool>,
    load_gen: Arc<AtomicU64>,
    loading_gen: Arc<AtomicU64>,
    seek_gen: Arc<AtomicU64>,
    audio_tx: Sender<AudioThreadCmd>,
    bg_tx: Arc<Mutex<Option<CbSender<BgAction>>>>,
    window_hidden: Arc<AtomicBool>,
    event_tx: CbSender<AppEvent>,
    repaint_notify: Arc<dyn Fn() + Send + Sync>,
    pub cache: AudioCache,
    // [audio] gapless / crossfade transitions & sleep timer
    transition: Arc<Mutex<TransitionState>>,
    next_provider: Arc<Mutex<Option<NextProvider>>>,
    sleep: Arc<Mutex<SleepTimer>>,
    sleep_armed: Arc<AtomicBool>,
    prefetch_seq: Arc<AtomicU64>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn drop_sink_detached(sink: Option<MixerDeviceSink>) {
    if let Some(s) = sink {
        let _ = std::thread::Builder::new()
            .name("audio-sink-drop".into())
            .spawn(move || drop(s));
    }
}

fn preferred_buffer_frames(rate: u32, supported: &cpal::SupportedBufferSize) -> u32 {
    // Target ~75 ms buffer (>= 512 frames) so 8 kHz Bluetooth HFP (`bthhfenum.sys`) and weak
    // Atom/Celeron CPUs avoid tiny 80-frame (10 ms) WASAPI shared-mode periods.
    let raw = ((u64::from(rate.max(8_000)) * 75) / 1_000).clamp(512, 16_384) as u32;
    let even = (raw + 1) & !1;
    match *supported {
        cpal::SupportedBufferSize::Range { min, max } if max > 0 && min <= max => {
            even.clamp(min.max(1), max)
        }
        _ => even.max(2),
    }
}

fn open_sink_on_device<F, E>(dev: cpal::Device, make_cb: &F) -> Option<MixerDeviceSink>
where
    F: Fn() -> E,
    E: FnMut(cpal::StreamError) + Clone + Send + 'static,
{
    if let Ok(default_cfg) = dev.default_output_config() {
        let frames = preferred_buffer_frames(default_cfg.sample_rate(), default_cfg.buffer_size());
        if let Ok(mut sink) = DeviceSinkBuilder::default()
            .with_device(dev.clone())
            .with_supported_config(&default_cfg)
            .with_buffer_size(cpal::BufferSize::Fixed(frames))
            .with_error_callback(make_cb())
            .open_stream()
        {
            sink.log_on_drop(false);
            return Some(sink);
        }
    }

    // Fallback: default buffer size + full format fallback (`open_sink_or_fallback`) if the driver
    // rejects `BufferSize::Fixed`.
    if let Ok(mut sink) = DeviceSinkBuilder::from_device(dev.clone()).and_then(|b| {
        b.with_buffer_size(cpal::BufferSize::Default)
            .with_error_callback(make_cb())
            .open_sink_or_fallback()
    }) {
        sink.log_on_drop(false);
        return Some(sink);
    }

    // Last-resort enumeration for Bluetooth HFP / USB dongles where `default_output_config()` fails
    // while `supported_output_configs()` exposes valid 8 kHz..192 kHz formats.
    if let Ok(configs) = supported_output_configs(&dev) {
        for cfg in configs {
            let frames = preferred_buffer_frames(cfg.sample_rate(), cfg.buffer_size());
            for buf_size in [cpal::BufferSize::Fixed(frames), cpal::BufferSize::Default] {
                if let Ok(mut sink) = DeviceSinkBuilder::default()
                    .with_device(dev.clone())
                    .with_supported_config(&cfg)
                    .with_buffer_size(buf_size)
                    .with_error_callback(make_cb())
                    .open_stream()
                {
                    sink.log_on_drop(false);
                    return Some(sink);
                }
            }
        }
    }

    None
}

/// Coalesces `first` with any queued commands in `cmd_rx`, draining duplicate `Reconnect`s so
/// `cmd_rx` never backs up while preserving the latest `SwitchDevice` target.
fn coalesce_audio_cmds(
    first: AudioThreadCmd,
    cmd_rx: &Receiver<AudioThreadCmd>,
    dev_thread: &Mutex<Option<String>>,
) -> (Option<String>, bool) {
    let mut switched = false;
    match first {
        AudioThreadCmd::Reconnect => {}
        AudioThreadCmd::SwitchDevice(new_dev) => {
            *lock_unpoisoned(dev_thread) = new_dev;
            switched = true;
        }
    }
    while let Ok(queued) = cmd_rx.try_recv() {
        match queued {
            AudioThreadCmd::Reconnect => {}
            AudioThreadCmd::SwitchDevice(new_dev) => {
                *lock_unpoisoned(dev_thread) = new_dev;
                switched = true;
            }
        }
    }
    (lock_unpoisoned(dev_thread).clone(), !switched)
}

fn open_device_sink_resilient(
    preferred_name: Option<&str>,
    reconnect_tx: &Sender<AudioThreadCmd>,
    error_flag: &Arc<AtomicBool>,
) -> Result<MixerDeviceSink, String> {
    let make_cb = || {
        let sent = Arc::new(AtomicBool::new(false));
        let tx = reconnect_tx.clone();
        let err_flag = error_flag.clone();
        move |_err: cpal::StreamError| {
            err_flag.store(true, Ordering::Release);
            if !sent.swap(true, Ordering::AcqRel) {
                let _ = tx.send(AudioThreadCmd::Reconnect);
            }
        }
    };

    if let Some(target_name) = preferred_name.filter(|s| !s.trim().is_empty()) {
        let host = cpal::default_host();
        if let Ok(mut devs) = host.output_devices() {
            if let Some(dev) = devs.find(|d| {
                d.description()
                    .ok()
                    .is_some_and(|desc| desc.name() == target_name)
            }) {
                if let Some(sink) = open_sink_on_device(dev, &make_cb) {
                    return Ok(sink);
                }
            }
        }
    }

    if let Some(default_dev) = cpal::default_host().default_output_device() {
        if let Some(sink) = open_sink_on_device(default_dev, &make_cb) {
            return Ok(sink);
        }
    }

    let host = cpal::default_host();
    if let Ok(devs) = host.output_devices() {
        for dev in devs {
            let is_null = dev
                .description()
                .map(|d| d.driver().is_some_and(|drv| drv == "null"))
                .unwrap_or(false);
            if is_null {
                continue;
            }
            if let Some(sink) = open_sink_on_device(dev, &make_cb) {
                return Ok(sink);
            }
        }
    }

    Err("No usable audio output device available".to_string())
}

impl AudioEngine {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        rt: tokio::runtime::Handle,
        cache_dir: PathBuf,
        initial_volume: f32,
        initial_speed: f32,
        initial_device: Option<String>,
        eq_params: Arc<EqParams>,
        event_tx: CbSender<AppEvent>,
        window_hidden: Arc<AtomicBool>,
        repaint_notify: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<AudioThreadCmd>();
        let device_ready = Arc::new(AtomicBool::new(false));
        let device_error = Arc::new(AtomicBool::new(false));
        let device_reconnected = Arc::new(AtomicBool::new(false));

        let (silent_mixer, _silent_out) = rodio::mixer::mixer(
            NonZeroU16::new(2).unwrap(),
            NonZeroU32::new(48_000).unwrap(),
        );
        let shared_mixer = Arc::new(Mutex::new(silent_mixer));
        let selected_device = Arc::new(Mutex::new(initial_device.clone()));

        let mixer_thread = shared_mixer.clone();
        let ready_thread = device_ready.clone();
        let err_thread = device_error.clone();
        let reconn_thread = device_reconnected.clone();
        let tx_thread = cmd_tx.clone();
        let dev_thread = selected_device.clone();

        let _ = std::thread::Builder::new()
            .name("audio-output".into())
            .spawn(move || {
                let mut retry_ms = DEVICE_RETRY_MIN_MS;
                let mut sink: Option<MixerDeviceSink> = loop {
                    let wanted = lock_unpoisoned(&dev_thread).clone();
                    match open_device_sink_resilient(wanted.as_deref(), &tx_thread, &err_thread) {
                        Ok(s) => break Some(s),
                        Err(_) => {
                            ready_thread.store(false, Ordering::Release);
                            err_thread.store(true, Ordering::Release);
                            match cmd_rx.recv_timeout(Duration::from_millis(retry_ms)) {
                                Ok(cmd) => {
                                    let (_, is_reconnect) =
                                        coalesce_audio_cmds(cmd, &cmd_rx, &dev_thread);
                                    if !is_reconnect {
                                        retry_ms = DEVICE_RETRY_MIN_MS;
                                    }
                                }
                                Err(RecvTimeoutError::Timeout) => {
                                    retry_ms = (retry_ms * 2).min(DEVICE_RETRY_MAX_MS);
                                }
                                Err(RecvTimeoutError::Disconnected) => return,
                            }
                        }
                    }
                };
                if let Some(ref s) = sink {
                    *lock_unpoisoned(&mixer_thread) = s.mixer().clone();
                }
                err_thread.store(false, Ordering::Release);
                ready_thread.store(sink.is_some(), Ordering::Release);
                reconn_thread.store(true, Ordering::Release);

                let mut last_reconnect = Instant::now() - Duration::from_secs(10);

                loop {
                    let next_event = if sink.is_some() {
                        cmd_rx.recv().map(Some).map_err(|_| ())
                    } else {
                        match cmd_rx.recv_timeout(Duration::from_millis(DEVICE_UNPLUGGED_POLL_MS)) {
                            Ok(cmd) => Ok(Some(cmd)),
                            Err(RecvTimeoutError::Timeout) => Ok(None),
                            Err(RecvTimeoutError::Disconnected) => Err(()),
                        }
                    };

                    let Ok(maybe_cmd) = next_event else {
                        break;
                    };

                    let (wanted, is_reconnect) = match maybe_cmd {
                        Some(cmd) => {
                            let (w, reconn) = coalesce_audio_cmds(cmd, &cmd_rx, &dev_thread);
                            if reconn
                                && last_reconnect.elapsed() < Duration::from_millis(450)
                                && !err_thread.load(Ordering::Acquire)
                                && sink.is_some()
                            {
                                continue;
                            }
                            if reconn {
                                last_reconnect = Instant::now();
                            }
                            (w, reconn)
                        }
                        None => (lock_unpoisoned(&dev_thread).clone(), true),
                    };

                    let had_sink = sink.is_some();
                    // Drop old sink asynchronously first so a hung WASAPI driver can't wedge us,
                    // and mark output unready immediately while `sink` is `None`.
                    drop_sink_detached(sink.take());
                    ready_thread.store(false, Ordering::Release);

                    let opened = if had_sink {
                        if is_reconnect {
                            std::thread::sleep(Duration::from_millis(120));
                        }
                        let mut res = None;
                        for delay in [0u64, 200, 450, 900, 1600] {
                            if delay > 0 {
                                std::thread::sleep(Duration::from_millis(delay));
                            }
                            if let Ok(new_sink) = open_device_sink_resilient(
                                wanted.as_deref(),
                                &tx_thread,
                                &err_thread,
                            ) {
                                res = Some(new_sink);
                                break;
                            }
                        }
                        res
                    } else {
                        open_device_sink_resilient(wanted.as_deref(), &tx_thread, &err_thread).ok()
                    };

                    if let Some(new_sink) = opened {
                        *lock_unpoisoned(&mixer_thread) = new_sink.mixer().clone();
                        sink = Some(new_sink);
                        err_thread.store(false, Ordering::Release);
                        ready_thread.store(true, Ordering::Release);
                        reconn_thread.store(true, Ordering::Release);
                    } else {
                        ready_thread.store(false, Ordering::Release);
                        err_thread.store(true, Ordering::Release);
                    }
                }
            });

        eq_params.dsp().set_speed(initial_speed); // [audio]
        let sleep_timer = SleepTimer::default();
        let sleep_armed = sleep_timer.armed_flag();
        let engine = Self {
            rt,
            player: Arc::new(Mutex::new(None)),
            mixer: shared_mixer,
            volume: Arc::new(Mutex::new(initial_volume.clamp(0.0, 1.0))),
            speed: Arc::new(Mutex::new(initial_speed.clamp(0.5, 2.0))),
            selected_device,
            eq_params,
            active: Arc::new(Mutex::new(None)),
            position_secs: Arc::new(Mutex::new(0.0)),
            pending_seek: Arc::new(Mutex::new(None)),
            has_track: Arc::new(AtomicBool::new(false)),
            snap_has_track: Arc::new(AtomicBool::new(false)),
            snap_is_playing: Arc::new(AtomicBool::new(false)),
            snap_pos_bits: Arc::new(AtomicU64::new(0.0f64.to_bits())),
            snap_dur_bits: Arc::new(AtomicU64::new(0.0f64.to_bits())),
            ended_notified: Arc::new(AtomicBool::new(false)),
            suppress_ended_until_ms: Arc::new(AtomicU64::new(0)),
            device_ready,
            device_error,
            device_reconnected,
            load_gen: Arc::new(AtomicU64::new(0)),
            loading_gen: Arc::new(AtomicU64::new(0)),
            seek_gen: Arc::new(AtomicU64::new(0)),
            audio_tx: cmd_tx,
            bg_tx: Arc::new(Mutex::new(None)),
            window_hidden,
            event_tx,
            repaint_notify,
            cache: AudioCache::new(cache_dir),
            // [audio]
            transition: Arc::new(Mutex::new(TransitionState::default())),
            next_provider: Arc::new(Mutex::new(None)),
            sleep: Arc::new(Mutex::new(sleep_timer)),
            sleep_armed,
            prefetch_seq: Arc::new(AtomicU64::new(0)),
        };

        engine.spawn_watcher();
        engine
    }

    pub fn attach_headless_tx(&self, tx: CbSender<BgAction>) {
        *lock_unpoisoned(&self.bg_tx) = Some(tx);
    }

    #[inline]
    fn store_snap_pos(&self, secs: f64) {
        let clean = if secs.is_finite() { secs.max(0.0) } else { 0.0 };
        self.snap_pos_bits.store(clean.to_bits(), Ordering::Release);
    }

    #[inline]
    fn store_snap_dur(&self, secs: f64) {
        let clean = if secs.is_finite() { secs.max(0.0) } else { 0.0 };
        self.snap_dur_bits.store(clean.to_bits(), Ordering::Release);
    }

    fn abort_active_live(&self) {
        if let Some(ref mut act) = *lock_unpoisoned(&self.active) {
            if let Some(live) = act.live.take() {
                live.abort();
            }
        }
    }

    fn spawn_watcher(&self) {
        let engine = self.clone();
        let _ = std::thread::Builder::new()
            .name("audio-watcher".into())
            .spawn(move || {
                let mut last_pos_ms = 0u64;
                let mut last_progress = Instant::now();
                let mut stall_cooldown = Instant::now();

                loop {
                    // Nothing loaded or paused: wake up far less often (zero tray spin).
                    let idle_ms = if engine.has_track.load(Ordering::Relaxed)
                        && engine.snap_is_playing.load(Ordering::Acquire)
                    {
                        WATCHER_INTERVAL_MS
                    } else {
                        WATCHER_IDLE_INTERVAL_MS
                    };
                    let idle_ms = engine.transition_tick_interval(idle_ms); // [audio]
                    std::thread::sleep(Duration::from_millis(idle_ms));

                    if engine.device_reconnected.swap(false, Ordering::Acquire) {
                        engine.reload_on_current_device();
                    }
                    engine.sleep_timer_tick(); // [audio]

                    if !engine.has_track.load(Ordering::Relaxed) {
                        last_pos_ms = 0;
                        last_progress = Instant::now();
                        continue;
                    }

                    if engine.loading_gen.load(Ordering::Acquire) != 0 {
                        last_progress = Instant::now();
                        continue;
                    }

                    let seek_in_flight = lock_unpoisoned(&engine.pending_seek)
                        .as_ref()
                        .is_some_and(|(_, at)| at.elapsed() < Duration::from_millis(900));
                    if seek_in_flight {
                        last_progress = Instant::now();
                        continue;
                    }

                    let snapshot = {
                        let guard = lock_unpoisoned(&engine.player);
                        match guard.as_ref() {
                            None => None,
                            Some(p) if p.empty() => Some((true, 0.0, !p.is_paused())),
                            Some(p) => Some((false, p.get_pos().as_secs_f64(), !p.is_paused())),
                        }
                    };

                    let Some((is_empty, wall_secs, playing)) = snapshot else {
                        engine.snap_is_playing.store(false, Ordering::Release);
                        continue;
                    };

                    if is_empty {
                        if engine.advance_on_empty() {
                            continue; // [audio] pre-buffered next track swapped in
                        }
                        engine.snap_is_playing.store(false, Ordering::Release);
                        let suppressed =
                            now_ms() < engine.suppress_ended_until_ms.load(Ordering::Relaxed);
                        if !engine.device_error.load(Ordering::Acquire)
                            && !suppressed
                            && !engine.ended_notified.swap(true, Ordering::Relaxed)
                        {
                            if engine.window_hidden.load(Ordering::Acquire) {
                                if let Some(ref tx) = *lock_unpoisoned(&engine.bg_tx) {
                                    let _ = tx.send(BgAction::AudioEnded);
                                }
                            } else {
                                let _ = engine.event_tx.send(AppEvent::AudioEnded);
                                (engine.repaint_notify)();
                            }
                        }
                        continue;
                    }

                    let speed = *lock_unpoisoned(&engine.speed);
                    let (updated_song_secs, dur) = {
                        let cur_song = *lock_unpoisoned(&engine.position_secs);
                        let (last_wall, dur) = {
                            let mut active = lock_unpoisoned(&engine.active);
                            if let Some(ref mut act) = *active {
                                let prev_wall = act.last_wall_pos_secs;
                                act.last_wall_pos_secs = wall_secs;
                                (prev_wall, act.duration_secs)
                            } else {
                                (wall_secs, 0.0)
                            }
                        };
                        let next_pos = advance_song_position(cur_song, last_wall, wall_secs, speed);
                        let clamped = if dur > 0.0 {
                            next_pos.min(dur)
                        } else {
                            next_pos
                        };
                        *lock_unpoisoned(&engine.position_secs) = clamped;
                        (clamped, dur)
                    };
                    engine.store_snap_pos(updated_song_secs);
                    engine.store_snap_dur(dur);
                    engine.snap_is_playing.store(playing, Ordering::Release);
                    engine.transition_tick(updated_song_secs, playing); // [audio]

                    let pos_ms = (updated_song_secs * 1000.0) as u64;
                    let now = Instant::now();
                    if !playing
                        || pos_ms > last_pos_ms
                        || pos_ms < last_pos_ms.saturating_sub(500)
                    {
                        last_pos_ms = pos_ms;
                        last_progress = now;
                        continue;
                    }

                    if now < stall_cooldown || is_stream_waiting() {
                        last_progress = now;
                        continue;
                    }

                    if now.duration_since(last_progress).as_millis() as u64 > STALL_THRESHOLD_MS {
                        let _ = engine.audio_tx.send(AudioThreadCmd::Reconnect);
                        stall_cooldown = now + Duration::from_millis(STALL_COOLDOWN_MS);
                        last_progress = now;
                    }
                }
            });
    }

    async fn ensure_output_ready(&self) {
        if self.device_error.load(Ordering::Acquire) || !self.device_ready.load(Ordering::Acquire) {
            let _ = self.audio_tx.send(AudioThreadCmd::Reconnect);
        }
        let deadline = Instant::now() + Duration::from_millis(DEVICE_INIT_WAIT_MS);
        while (!self.device_ready.load(Ordering::Acquire)
            || self.device_error.load(Ordering::Acquire))
            && Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    fn abort_if_no_output_device(&self, generation: u64) -> bool {
        if self.device_ready.load(Ordering::Acquire) {
            return false;
        }
        if self.load_gen.load(Ordering::Acquire) != generation {
            return true;
        }
        self.clear_loading_if(generation);
        self.abort_active_live();
        self.pause();
        let _ = self.event_tx.send(AppEvent::TrackLoadFailed {
            generation,
            error: NO_OUTPUT_DEVICE_ERR.to_string(),
        });
        (self.repaint_notify)();
        true
    }

    fn suppress_ended(&self) {
        self.suppress_ended_until_ms
            .store(now_ms() + ENDED_SUPPRESS_MS, Ordering::Relaxed);
    }

    fn clear_loading_if(&self, generation: u64) {
        let _ = self
            .loading_gen
            .compare_exchange(generation, 0, Ordering::Release, Ordering::Relaxed);
    }

    #[allow(clippy::too_many_arguments)]
    fn commit_player(
        &self,
        generation: u64,
        new_player: Player,
        bass_duck: Arc<BassDuckControl>,
        meta: ActiveSource,
        initial_pos_secs: f64,
    ) {
        let track_id = meta.track_id;
        self.suppress_ended();
        self.abort_active_live();
        self.clear_loading_if(generation);
        // [audio] clean up any active crossfade and stale/appended next-track state
        let (stale_next, prev_xf) = {
            let mut tr = lock_unpoisoned(&self.transition);
            tr.auto_advanced = None;
            tr.active_bass_duck = Some(bass_duck);
            let stale = match std::mem::take(&mut tr.next) {
                NextState::Idle => NextState::Idle,
                NextState::Appended { for_track, next, .. } if for_track == meta.track_id => {
                    tr.next = NextState::Ready { for_track, next };
                    NextState::Idle
                }
                other if other.for_track() == Some(meta.track_id) => {
                    tr.next = other;
                    NextState::Idle
                }
                other => other,
            };
            (stale, tr.crossfade.take())
        };
        Self::abort_next_state(stale_next);
        if let Some(xf) = prev_xf {
            xf.outgoing_bass_duck.reset();
            xf.outgoing.stop();
        }
        let initial_playing = !new_player.is_paused() && !new_player.empty();
        let dur_secs = meta.duration_secs;
        {
            let mut guard = lock_unpoisoned(&self.player);
            if let Some(old) = guard.take() {
                old.stop();
            }
            *guard = Some(new_player);
        }
        *lock_unpoisoned(&self.active) = Some(meta);
        *lock_unpoisoned(&self.position_secs) = initial_pos_secs;
        self.store_snap_pos(initial_pos_secs);
        self.store_snap_dur(dur_secs);
        self.snap_is_playing.store(initial_playing, Ordering::Release);
        self.has_track.store(true, Ordering::Relaxed);
        self.snap_has_track.store(true, Ordering::Release);
        self.ended_notified.store(false, Ordering::Relaxed);
        self.maybe_spawn_outro_analysis(track_id);
    }

    fn reload_on_current_device(&self) {
        let (src_snapshot, resume_pos, was_paused) = {
            let active = lock_unpoisoned(&self.active);
            let Some(ref src) = *active else {
                return;
            };
            let paused = lock_unpoisoned(&self.player)
                .as_ref()
                .map(|pl| pl.is_paused())
                .unwrap_or(false);
            let pos = *lock_unpoisoned(&self.position_secs);
            (src.clone(), pos, paused)
        };

        let speed = *lock_unpoisoned(&self.speed);
        if let Some(ref path) = src_snapshot.cached_path {
            if let Ok(bp) =
                self.build_player_from_file_at_offset(path, was_paused, speed, resume_pos)
            {
                self.suppress_ended();
                if let Some(ref mut act) = *lock_unpoisoned(&self.active) {
                    act.base_offset_secs = bp.applied_seek_secs;
                    act.last_wall_pos_secs = 0.0;
                }
                *lock_unpoisoned(&self.position_secs) = bp.applied_seek_secs;
                let now_playing = !bp.player.is_paused() && !bp.player.empty();
                lock_unpoisoned(&self.transition).active_bass_duck = Some(bp.bass_duck);
                {
                    let mut guard = lock_unpoisoned(&self.player);
                    if let Some(old) = guard.take() {
                        old.stop();
                    }
                    *guard = Some(bp.player);
                }
                self.store_snap_pos(bp.applied_seek_secs);
                self.snap_is_playing.store(now_playing, Ordering::Release);
                return;
            }
        }

        // Uncached live-streaming track: spawn async recovery stream from `resume_pos`.
        let Some(client) = src_snapshot.client.clone() else {
            return;
        };
        let generation = self.load_gen.fetch_add(1, Ordering::AcqRel) + 1;
        self.loading_gen.store(generation, Ordering::Release);
        self.abort_active_live();
        if let Some(old) = lock_unpoisoned(&self.player).take() {
            old.stop();
        }
        self.snap_is_playing.store(false, Ordering::Release);
        let eng = self.clone();
        self.rt.spawn(async move {
            eng.stream_from_offset_pipeline(
                client,
                src_snapshot.track_id,
                resume_pos,
                src_snapshot.duration_secs,
                src_snapshot.prefer_hq,
                src_snapshot.cache_limit_mb,
                was_paused,
                generation,
            )
            .await;
        });
    }

    fn build_player_from_file_at_offset(
        &self,
        path: &PathBuf,
        start_paused: bool,
        target_speed: f32,
        initial_seek_secs: f64,
    ) -> Result<BuiltPlayer, String> {
        let mut file =
            File::open(path).map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
        let byte_len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let mut head = [0u8; 64];
        let n = file.read(&mut head).unwrap_or(0);
        file.seek(SeekFrom::Start(0))
            .map_err(|e| format!("Failed to rewind {}: {e}", path.display()))?;

        let opus = is_ogg_opus(&head[..n]);
        let mixer = lock_unpoisoned(&self.mixer).clone();
        let vol = *lock_unpoisoned(&self.volume);
        let built = create_player_from_reader_with_format(
            file,
            byte_len,
            true,
            opus,
            &mixer,
            vol,
            target_speed,
            initial_seek_secs,
            self.eq_params.clone(),
            start_paused,
        )?;
        lock_unpoisoned(&self.transition).active_format = Some(built.format);
        Ok(built)
    }

    pub fn set_output_device(&self, device_name: Option<String>) {
        self.stop_crossfade_and_restore_vol();
        let _ = self.audio_tx.send(AudioThreadCmd::SwitchDevice(device_name));
    }

    pub fn set_speed(&self, speed: f32) {
        let clamped = speed.clamp(0.5, 2.0);
        *lock_unpoisoned(&self.speed) = clamped;
        self.eq_params.dsp().set_speed(clamped);
        let player_spd = self.eq_params.dsp().player_speed(clamped);
        if let Some(ref p) = *lock_unpoisoned(&self.player) {
            p.set_speed(player_spd);
        }
        if let Some(ref xf) = lock_unpoisoned(&self.transition).crossfade {
            xf.outgoing.set_speed(player_spd);
        }
    }

    // [audio]
    pub fn apply_dsp_config(&self, cfg: &AppConfig) {
        self.eq_params.dsp().apply_config(cfg);
        let spd = *lock_unpoisoned(&self.speed);
        let player_spd = self.eq_params.dsp().player_speed(spd);
        if let Some(ref p) = *lock_unpoisoned(&self.player) {
            p.set_speed(player_spd);
        }
        if let Some(ref xf) = lock_unpoisoned(&self.transition).crossfade {
            xf.outgoing.set_speed(player_spd);
            if !cfg.smart_crossfade {
                xf.outgoing_bass_duck.reset();
            }
        }
        if cfg.smart_crossfade {
            if let Some(tid) = self.active_track_id() {
                self.maybe_spawn_outro_analysis(tid);
            }
        }
        if !cfg.gapless && cfg.crossfade_secs < 0.05 {
            let stale = {
                let mut tr = lock_unpoisoned(&self.transition);
                if matches!(tr.next, NextState::Appended { .. }) {
                    NextState::Idle
                } else {
                    std::mem::take(&mut tr.next)
                }
            };
            Self::abort_next_state(stale);
        }
    }

    pub fn set_eq(&self, enabled: bool, gains: &Gains, no_clip: bool) {
        self.eq_params.set(enabled, gains, no_clip);
    }

    pub fn eq_active(&self) -> bool {
        self.eq_params.is_active()
    }

    pub fn active_track_id(&self) -> Option<u64> {
        lock_unpoisoned(&self.active).as_ref().map(|a| a.track_id)
    }

    pub fn cache_stats(&self) -> (u64, usize) {
        self.cache.stats()
    }

    pub fn clear_cache(&self) -> Result<usize, String> {
        self.cache.clear(self.active_track_id())
    }

    #[allow(dead_code)]
    pub fn selected_device(&self) -> Option<String> {
        lock_unpoisoned(&self.selected_device).clone()
    }

    /// Plays a track by ID cleanly from `0.0s` (cached file first, else streaming `.part`).
    pub fn play_track(&self, client: SoundCloudClient, req: PlayTrackRequest) -> u64 {
        if let Some(claimed_gen) = self.try_claim_auto_advance(&client, &req) {
            return claimed_gen; // [audio] seamless gapless / crossfade transition already active
        }
        self.cancel_all_transitions();
        let generation = self.load_gen.fetch_add(1, Ordering::AcqRel) + 1;
        self.loading_gen.store(generation, Ordering::Release);
        self.seek_gen.fetch_add(1, Ordering::AcqRel);
        *lock_unpoisoned(&self.pending_seek) = None;
        self.abort_active_live();

        let engine = self.clone();
        let fallback_duration = (req.duration_hint_ms as f64) / 1000.0;

        self.rt.spawn(async move {
            engine.ensure_output_ready().await;
            if engine.abort_if_no_output_device(generation) {
                return;
            }

            // 1. Fast cached path (opens File via 64 KB BufReader, zero full-track RAM).
            if let Some(cached) = engine.cache.resolve_valid_cached(req.track_id) {
                let engine_clone = engine.clone();
                let path_clone = cached.clone();
                let speed = *lock_unpoisoned(&engine.speed);
                let res = tokio::task::spawn_blocking(move || {
                    engine_clone.build_player_from_file_at_offset(&path_clone, false, speed, 0.0)
                })
                .await
                .map_err(|e| format!("Audio decode join failed: {e}"))
                .and_then(|r| r);

                if engine.load_gen.load(Ordering::Acquire) != generation {
                    if let Ok(bp) = res {
                        bp.player.stop();
                    }
                    return;
                }
                match res {
                    Ok(bp) => {
                        if is_poisoned_preview_cache(fallback_duration, bp.duration_secs) {
                            bp.player.stop();
                            let _ = std::fs::remove_file(&cached);
                            let _ = std::fs::remove_file(engine.cache.quality_path(req.track_id));
                        } else {
                            let dur = bp
                                .duration_secs
                                .unwrap_or(fallback_duration)
                                .max(fallback_duration);
                            let quality = engine.cache.read_quality(req.track_id);
                            engine.commit_player(
                                generation,
                                bp.player,
                                bp.bass_duck,
                                ActiveSource {
                                    track_id: req.track_id,
                                    cached_path: Some(cached),
                                    duration_secs: dur,
                                    base_offset_secs: 0.0,
                                    last_wall_pos_secs: 0.0,
                                    prefer_hq: req.prefer_hq,
                                    cache_limit_mb: req.cache_limit_mb,
                                    client: Some(client),
                                    live: None,
                                    outro_trim_secs: 0.0,
                                    outro_analyzed: false,
                                },
                                0.0,
                            );
                            let _ = engine
                                .event_tx
                                .send(AppEvent::TrackLoadReady { generation, quality });
                            (engine.repaint_notify)();
                            return;
                        }
                    }
                    Err(_) => {
                        let _ = std::fs::remove_file(&cached);
                        let _ = std::fs::remove_file(engine.cache.quality_path(req.track_id));
                    }
                }
            }

            // 2. Streaming download from 0.0s with full-track disk caching.
            engine
                .stream_from_offset_pipeline(
                    client,
                    req.track_id,
                    0.0,
                    fallback_duration,
                    req.prefer_hq,
                    req.cache_limit_mb,
                    false,
                    generation,
                )
                .await;
        });

        generation
    }

    /// Zero-deadlock asynchronous seek from ANY thread:
    /// seeks on `spawn_blocking` pre-append (cached) or streams from HLS/Range offset (uncached).
    pub fn seek_async(&self, client: SoundCloudClient, target_secs: f64) {
        if !target_secs.is_finite() {
            return;
        }
        let Some((src, was_paused)) = ({
            let active = lock_unpoisoned(&self.active);
            let paused = lock_unpoisoned(&self.player)
                .as_ref()
                .map(|p| p.is_paused())
                .unwrap_or(false);
            active.as_ref().map(|a| (a.clone(), paused))
        }) else {
            return;
        };

        let clamped = target_secs.clamp(0.0, src.duration_secs.max(target_secs));
        let sgen = self.seek_gen.fetch_add(1, Ordering::AcqRel) + 1;
        self.suppress_ended();
        *lock_unpoisoned(&self.pending_seek) = Some((sgen, Instant::now()));
        *lock_unpoisoned(&self.position_secs) = clamped;
        self.store_snap_pos(clamped);
        self.ended_notified.store(false, Ordering::Relaxed);

        let engine = self.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(SEEK_COALESCE_MS)).await;
            if engine.seek_gen.load(Ordering::Acquire) != sgen {
                return;
            }

            engine.ensure_output_ready().await;
            if engine.seek_gen.load(Ordering::Acquire) != sgen {
                return;
            }

            // Path A: Full file cached on disk -> seek pre-append on blocking pool (never Player::try_seek!).
            let resolved_cache = src
                .cached_path
                .clone()
                .or_else(|| engine.cache.resolve_valid_cached(src.track_id));
            if let Some(path) = resolved_cache {
                let eng = engine.clone();
                let path_c = path.clone();
                let target_speed = *lock_unpoisoned(&engine.speed);
                let built = tokio::task::spawn_blocking(move || {
                    eng.build_player_from_file_at_offset(&path_c, was_paused, target_speed, clamped)
                })
                .await
                .map_err(|e| format!("Cached seek join error: {e}"))
                .and_then(|r| r);

                if engine.seek_gen.load(Ordering::Acquire) != sgen {
                    if let Ok(bp) = built {
                        bp.player.stop();
                    }
                    return;
                }

                if let Ok(bp) = built {
                    let generation = engine.load_gen.load(Ordering::Acquire);
                    engine.commit_player(
                        generation,
                        bp.player,
                        bp.bass_duck,
                        ActiveSource {
                            track_id: src.track_id,
                            cached_path: Some(path),
                            duration_secs: src.duration_secs,
                            base_offset_secs: bp.applied_seek_secs,
                            last_wall_pos_secs: 0.0,
                            prefer_hq: src.prefer_hq,
                            cache_limit_mb: src.cache_limit_mb,
                            client: Some(client),
                            live: None,
                            outro_trim_secs: src.outro_trim_secs,
                            outro_analyzed: src.outro_analyzed,
                        },
                        bp.applied_seek_secs,
                    );
                    engine.clear_pending_seek(sgen);
                    (engine.repaint_notify)();
                    return;
                }
            }

            // Path B: Uncached live track -> abort previous stream cleanly and open at target offset.
            let generation = engine.load_gen.fetch_add(1, Ordering::AcqRel) + 1;
            engine.loading_gen.store(generation, Ordering::Release);
            engine.abort_active_live();
            if let Some(old) = lock_unpoisoned(&engine.player).take() {
                old.stop();
            }
            engine.snap_is_playing.store(false, Ordering::Release);

            let _ = engine.event_tx.send(AppEvent::TrackBuffering {
                generation,
                buffering: true,
            });
            (engine.repaint_notify)();

            engine
                .stream_from_offset_pipeline(
                    client,
                    src.track_id,
                    clamped,
                    src.duration_secs,
                    src.prefer_hq,
                    src.cache_limit_mb,
                    was_paused,
                    generation,
                )
                .await;
            engine.clear_pending_seek(sgen);
        });
    }

    fn clear_pending_seek(&self, sgen: u64) {
        let mut g = lock_unpoisoned(&self.pending_seek);
        if g.is_some_and(|(id, _)| id == sgen) {
            *g = None;
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn stream_from_offset_pipeline(
        &self,
        client: SoundCloudClient,
        track_id: u64,
        start_offset_secs: f64,
        fallback_duration: f64,
        prefer_hq: bool,
        cache_limit_mb: u64,
        start_paused: bool,
        generation: u64,
    ) {
        let seeking_mid = start_offset_secs > 0.5;
        let part_path = if seeking_mid {
            self.cache.seek_part_path(track_id, generation)
        } else {
            self.cache.part_path(track_id, generation)
        };
        let final_path = self.cache.track_path(track_id);

        let live_guard = register_live(track_id, part_path.clone());
        let live_ref = live_guard.live.clone();
        let sink = match DiskStreamSink::create(part_path.clone(), live_ref.clone()) {
            Ok(s) => Arc::new(s),
            Err(err) => {
                self.clear_loading_if(generation);
                let _ = self
                    .event_tx
                    .send(AppEvent::TrackLoadFailed { generation, error: err });
                (self.repaint_notify)();
                return;
            }
        };

        let dl_client = client.clone();
        let dl_sink = sink.clone();
        let dl_final = final_path.clone();
        let dl_part = part_path.clone();
        let dl_task = tokio::spawn(async move {
            let res = dl_client
                .stream_track_from_offset(
                    track_id,
                    prefer_hq,
                    start_offset_secs,
                    fallback_duration,
                    dl_sink.as_ref(),
                )
                .await;
            match res {
                Ok(outcome) => {
                    live_guard.complete();
                    if outcome.is_complete_from_zero {
                        dl_sink.finalize_to(&dl_final)?;
                    }
                    Ok(outcome)
                }
                Err(e) => {
                    drop(live_guard);
                    let _ = std::fs::remove_file(&dl_part);
                    Err(e)
                }
            }
        });

        let mut next_probe_bytes = if seeking_mid {
            STREAM_SEEK_START_BYTES
        } else {
            STREAM_START_BYTES
        };

        let mut stream_started = false;
        let mut active_quality = if prefer_hq {
            StreamQuality::Hq256
        } else {
            StreamQuality::Standard
        };

        loop {
            if self.load_gen.load(Ordering::Acquire) != generation || live_ref.is_aborted() {
                live_ref.abort();
                dl_task.abort();
                self.clear_loading_if(generation);
                let _ = std::fs::remove_file(&part_path);
                return;
            }

            if let Some(live) = get_live(track_id) {
                if Arc::ptr_eq(&live, &live_ref) {
                    let written = live.written();
                    let total = live.total();
                    let ready = written >= next_probe_bytes
                        || (!live.is_running() && written > 0)
                        || (total > 0 && written >= total);
                    if ready {
                        let origin_secs = live.start_offset_secs();
                        let live_for_decode = live.clone();
                        let engine_for_decode = self.clone();
                        let built = tokio::task::spawn_blocking(move || {
                            let mut head = [0u8; 64];
                            let n = File::open(&live_for_decode.part_path)
                                .and_then(|mut f| f.read(&mut head))
                                .map_err(|e| format!("Open live stream failed: {e}"))?;
                            let opus = is_ogg_opus(&head[..n]);
                            let total = live_for_decode.total();
                            let reader = GrowingReader::open(live_for_decode.clone())
                                .map_err(|e| format!("GrowingReader failed: {e}"))?;
                            let mixer = lock_unpoisoned(&engine_for_decode.mixer).clone();
                            let vol = *lock_unpoisoned(&engine_for_decode.volume);
                            let speed = *lock_unpoisoned(&engine_for_decode.speed);
                            live_for_decode.set_read_timeout(PROBE_READ_STALL_LIMIT);
                            let res = create_player_from_reader_with_format(
                                reader,
                                total,
                                false,
                                opus,
                                &mixer,
                                vol,
                                speed,
                                0.0,
                                engine_for_decode.eq_params.clone(),
                                start_paused,
                            );
                            live_for_decode.set_read_timeout(STEADY_READ_STALL_LIMIT);
                            res
                        })
                        .await
                        .map_err(|e| format!("Live decode task error: {e}"))
                        .and_then(|r| r);

                        if self.load_gen.load(Ordering::Acquire) != generation
                            || live_ref.is_aborted()
                        {
                            if let Ok(bp) = built {
                                bp.player.stop();
                            }
                            live_ref.abort();
                            dl_task.abort();
                            self.clear_loading_if(generation);
                            let _ = std::fs::remove_file(&part_path);
                            return;
                        }

                        match built {
                            Ok(bp) => {
                                let player = bp.player;
                                let decoded_dur = bp.duration_secs;
                                lock_unpoisoned(&self.transition).active_format = Some(bp.format);
                                let is_preview = live_ref.is_preview();
                                if is_preview {
                                    active_quality = StreamQuality::Preview;
                                }
                                let live_dur = live_ref.resolved_duration_secs().unwrap_or(0.0);
                                let dur = if is_preview {
                                    decoded_dur
                                        .or_else(|| live_ref.resolved_duration_secs())
                                        .unwrap_or(30.0)
                                } else {
                                    fallback_duration
                                        .max(decoded_dur.unwrap_or(0.0))
                                        .max(live_dur)
                                };
                                self.commit_player(
                                    generation,
                                    player,
                                    bp.bass_duck,
                                    ActiveSource {
                                        track_id,
                                        cached_path: None,
                                        duration_secs: dur,
                                        base_offset_secs: origin_secs,
                                        last_wall_pos_secs: 0.0,
                                        prefer_hq,
                                        cache_limit_mb,
                                        client: Some(client.clone()),
                                        live: Some(live_ref.clone()),
                                        outro_trim_secs: 0.0,
                                        outro_analyzed: false,
                                    },
                                    origin_secs,
                                );
                                let _ = self.event_tx.send(AppEvent::TrackLoadReady {
                                    generation,
                                    quality: active_quality,
                                });
                                (self.repaint_notify)();
                                stream_started = true;
                                break;
                            }
                            Err(_) => {
                                // Retry after receiving additional bytes (covers late moov atoms).
                                next_probe_bytes = written.saturating_add(STREAM_RETRY_STEP_BYTES);
                            }
                        }
                    }
                }
            }

            if dl_task.is_finished() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }

        match dl_task.await {
            Ok(Ok(outcome)) => {
                if self.load_gen.load(Ordering::Acquire) != generation {
                    let _ = std::fs::remove_file(&part_path);
                    return;
                }
                active_quality = outcome.quality;
                if outcome.is_complete_from_zero {
                    self.cache.write_quality(track_id, outcome.quality);
                }

                if stream_started {
                    let resolved_dur = outcome
                        .resolved_duration_secs
                        .unwrap_or(0.0)
                        .max(live_ref.resolved_duration_secs().unwrap_or(0.0));
                    if let Some(ref mut act) = *lock_unpoisoned(&self.active) {
                        if act.track_id == track_id {
                            if outcome.quality.is_preview() {
                                act.duration_secs = if resolved_dur > 1.0 { resolved_dur } else { 30.0 };
                            } else {
                                if outcome.is_complete_from_zero {
                                    act.cached_path = Some(final_path.clone());
                                }
                                if resolved_dur > act.duration_secs {
                                    act.duration_secs = resolved_dur;
                                }
                            }
                            act.live = None;
                            self.store_snap_dur(act.duration_secs);
                        }
                    }
                    if outcome.is_complete_from_zero && !outcome.quality.is_preview() {
                        self.maybe_spawn_outro_analysis(track_id);
                    }
                    let _ = self.event_tx.send(AppEvent::TrackLoadReady {
                        generation,
                        quality: active_quality,
                    });
                    (self.repaint_notify)();
                    if !outcome.is_complete_from_zero {
                        // Do not leave orphaned seek part once player finishes or re-opens.
                    }
                } else {
                    let decode_path = if outcome.is_complete_from_zero {
                        final_path.clone()
                    } else {
                        part_path.clone()
                    };
                    let seek_to = if outcome.is_complete_from_zero && seeking_mid {
                        start_offset_secs
                    } else {
                        0.0
                    };
                    let origin = if outcome.is_complete_from_zero {
                        seek_to
                    } else {
                        live_ref.start_offset_secs()
                    };
                    let engine_clone = self.clone();
                    let speed = *lock_unpoisoned(&self.speed);
                    let built = tokio::task::spawn_blocking(move || {
                        engine_clone.build_player_from_file_at_offset(
                            &decode_path,
                            start_paused,
                            speed,
                            seek_to,
                        )
                    })
                    .await
                    .map_err(|e| format!("Audio decode join failed: {e}"))
                    .and_then(|r| r);

                    if self.load_gen.load(Ordering::Acquire) != generation {
                        if let Ok(bp) = built {
                            bp.player.stop();
                        }
                        if !outcome.is_complete_from_zero {
                            let _ = std::fs::remove_file(&part_path);
                        }
                        return;
                    }

                    match built {
                        Ok(bp) => {
                            let decoded_dur = bp.duration_secs;
                            let dur = if outcome.quality.is_preview() {
                                decoded_dur
                                    .or(outcome.resolved_duration_secs)
                                    .or_else(|| live_ref.resolved_duration_secs())
                                    .unwrap_or(30.0)
                            } else {
                                decoded_dur
                                    .unwrap_or(fallback_duration)
                                    .max(fallback_duration)
                                    .max(outcome.resolved_duration_secs.unwrap_or(0.0))
                                    .max(live_ref.resolved_duration_secs().unwrap_or(0.0))
                            };
                            self.commit_player(
                                generation,
                                bp.player,
                                bp.bass_duck,
                                ActiveSource {
                                    track_id,
                                    cached_path: outcome.is_complete_from_zero.then_some(final_path),
                                    duration_secs: dur,
                                    base_offset_secs: origin,
                                    last_wall_pos_secs: 0.0,
                                    prefer_hq,
                                    cache_limit_mb,
                                    client: Some(client),
                                    live: None,
                                    outro_trim_secs: 0.0,
                                    outro_analyzed: false,
                                },
                                origin,
                            );
                            let _ = self.event_tx.send(AppEvent::TrackLoadReady {
                                generation,
                                quality: active_quality,
                            });
                        }
                        Err(e) => {
                            self.clear_loading_if(generation);
                            let _ = self.event_tx.send(AppEvent::TrackLoadFailed {
                                generation,
                                error: e,
                            });
                        }
                    }
                    if !outcome.is_complete_from_zero {
                        let _ = std::fs::remove_file(&part_path);
                    }
                    (self.repaint_notify)();
                }

                if outcome.is_complete_from_zero {
                    let cache = self.cache.clone();
                    tokio::task::spawn_blocking(move || {
                        cache.enforce_limit(cache_limit_mb, Some(track_id));
                    });
                }
            }
            Ok(Err(err)) => {
                self.clear_loading_if(generation);
                let _ = std::fs::remove_file(&part_path);
                if self.load_gen.load(Ordering::Acquire) == generation && !stream_started {
                    let _ = self.event_tx.send(AppEvent::TrackLoadFailed {
                        generation,
                        error: err,
                    });
                    (self.repaint_notify)();
                }
            }
            Err(err) => {
                self.clear_loading_if(generation);
                let _ = std::fs::remove_file(&part_path);
                if self.load_gen.load(Ordering::Acquire) == generation && !stream_started {
                    let _ = self.event_tx.send(AppEvent::TrackLoadFailed {
                        generation,
                        error: format!("Download task failed: {err}"),
                    });
                    (self.repaint_notify)();
                }
            }
        }
    }

    pub fn play(&self) {
        if self.device_error.load(Ordering::Acquire) {
            let _ = self.audio_tx.send(AudioThreadCmd::Reconnect);
        }
        if let Some(ref p) = *lock_unpoisoned(&self.player) {
            p.play();
            let now_playing = !p.is_paused() && !p.empty();
            self.snap_is_playing.store(now_playing, Ordering::Release);
        }
    }

    pub fn pause(&self) {
        self.stop_crossfade_and_restore_vol();
        if let Some(ref p) = *lock_unpoisoned(&self.player) {
            p.pause();
        }
        self.snap_is_playing.store(false, Ordering::Release);
    }

    pub fn toggle_pause(&self) -> bool {
        let was_paused = lock_unpoisoned(&self.player)
            .as_ref()
            .map(|p| p.is_paused());
        let Some(paused) = was_paused else {
            self.snap_is_playing.store(false, Ordering::Release);
            return false;
        };
        if paused {
            if self.device_error.load(Ordering::Acquire) {
                let _ = self.audio_tx.send(AudioThreadCmd::Reconnect);
            }
            let mut now_playing = false;
            if let Some(ref p) = *lock_unpoisoned(&self.player) {
                p.play();
                now_playing = !p.is_paused() && !p.empty();
            }
            self.snap_is_playing.store(now_playing, Ordering::Release);
            true
        } else {
            self.stop_crossfade_and_restore_vol();
            if let Some(ref p) = *lock_unpoisoned(&self.player) {
                p.pause();
            }
            self.snap_is_playing.store(false, Ordering::Release);
            false
        }
    }

    pub fn stop(&self) {
        self.has_track.store(false, Ordering::Relaxed);
        self.snap_has_track.store(false, Ordering::Release);
        self.snap_is_playing.store(false, Ordering::Release);
        self.store_snap_pos(0.0);
        self.store_snap_dur(0.0);
        self.load_gen.fetch_add(1, Ordering::AcqRel);
        self.loading_gen.store(0, Ordering::Release);
        self.seek_gen.fetch_add(1, Ordering::AcqRel);
        *lock_unpoisoned(&self.pending_seek) = None;
        self.cancel_all_transitions();
        self.abort_active_live();
        if let Some(old) = lock_unpoisoned(&self.player).take() {
            old.stop();
        }
        *lock_unpoisoned(&self.active) = None;
        *lock_unpoisoned(&self.position_secs) = 0.0;
    }

    pub fn set_volume(&self, vol: f32) {
        let clamped = vol.clamp(0.0, 1.0);
        *lock_unpoisoned(&self.volume) = clamped;
        let xf_t = lock_unpoisoned(&self.transition)
            .crossfade
            .as_ref()
            .map(|xf| {
                let dur = xf.duration_secs.max(0.05);
                (xf.started_at.elapsed().as_secs_f64() / dur).clamp(0.0, 1.0) as f32
            });
        if let Some(t) = xf_t {
            if let Some(ref p) = *lock_unpoisoned(&self.player) {
                p.set_volume((clamped * crossfade_gain(t)).clamp(0.0, 1.0));
            }
            if let Some(ref xf) = lock_unpoisoned(&self.transition).crossfade {
                xf.outgoing
                    .set_volume((clamped * crossfade_gain(1.0 - t)).clamp(0.0, 1.0));
            }
        } else if let Some(ref p) = *lock_unpoisoned(&self.player) {
            p.set_volume(clamped);
        }
    }

    // ── [audio] Gapless / Crossfade & Sleep Timer ────────────────────────────

    pub fn set_next_provider(&self, provider: NextProvider) {
        *lock_unpoisoned(&self.next_provider) = Some(provider);
    }

    pub fn set_sleep_timer(&self, mode: Option<SleepMode>) {
        match mode {
            Some(m) => {
                let mut st = lock_unpoisoned(&self.sleep);
                let _ = st.cancel();
                st.arm(m, Instant::now());
            }
            None => {
                let _ = lock_unpoisoned(&self.sleep).cancel();
            }
        }
        self.eq_params.dsp().fade_master(1.0, 0.15);
    }

    pub fn sleep_status(&self) -> Option<SleepStatus> {
        if !self.sleep_armed.load(Ordering::Acquire) {
            return None;
        }
        let rem = self.track_remaining_wall_secs();
        lock_unpoisoned(&self.sleep).status(Instant::now(), rem)
    }

    fn track_remaining_wall_secs(&self) -> Option<f64> {
        if !self.snap_has_track.load(Ordering::Acquire) {
            return None;
        }
        let dur = f64::from_bits(self.snap_dur_bits.load(Ordering::Acquire));
        if dur <= 0.0 {
            return None;
        }
        let pos = f64::from_bits(self.snap_pos_bits.load(Ordering::Acquire));
        let spd = self.eq_params.dsp().speed();
        Some(((dur - pos).max(0.0)) / f64::from(spd.max(0.1)))
    }

    fn sleep_end_of_track_armed(&self) -> bool {
        self.sleep_armed.load(Ordering::Acquire)
            && lock_unpoisoned(&self.sleep).end_of_track_armed()
    }

    fn consume_sleep_end_of_track(&self) -> bool {
        if !self.sleep_armed.load(Ordering::Acquire) {
            return false;
        }
        let armed = {
            let mut st = lock_unpoisoned(&self.sleep);
            if st.end_of_track_armed() {
                let _ = st.cancel();
                true
            } else {
                false
            }
        };
        if armed {
            self.pause();
            self.eq_params.dsp().fade_master(1.0, 0.15);
            if self.window_hidden.load(Ordering::Acquire) {
                if let Some(ref tx) = *lock_unpoisoned(&self.bg_tx) {
                    let _ = tx.send(BgAction::Pause);
                }
            } else {
                (self.repaint_notify)();
            }
        }
        armed
    }

    fn sleep_timer_tick(&self) {
        if !self.sleep_armed.load(Ordering::Acquire) {
            return;
        }
        let rem = self.track_remaining_wall_secs();
        let act = lock_unpoisoned(&self.sleep).tick(Instant::now(), rem);
        match act {
            SleepAction::None => {}
            SleepAction::StartFade(secs) => {
                self.eq_params.dsp().fade_master(0.0, secs);
            }
            SleepAction::Pause => {
                self.pause();
                self.eq_params.dsp().fade_master(1.0, 0.15);
                if self.window_hidden.load(Ordering::Acquire) {
                    if let Some(ref tx) = *lock_unpoisoned(&self.bg_tx) {
                        let _ = tx.send(BgAction::Pause);
                    }
                } else {
                    (self.repaint_notify)();
                }
            }
        }
    }

    fn abort_next_state(state: NextState) {
        if let NextState::Fetching { abort, .. } = state {
            abort.abort();
        }
    }

    fn stop_crossfade_and_restore_vol(&self) {
        let old_xf = lock_unpoisoned(&self.transition).crossfade.take();
        if let Some(xf) = old_xf {
            xf.outgoing_bass_duck.reset();
            xf.outgoing.stop();
            let vol = *lock_unpoisoned(&self.volume);
            if let Some(ref p) = *lock_unpoisoned(&self.player) {
                p.set_volume(vol);
            }
        }
    }

    fn cancel_all_transitions(&self) {
        let (prev_next, prev_xf) = {
            let mut tr = lock_unpoisoned(&self.transition);
            tr.auto_advanced = None;
            (std::mem::take(&mut tr.next), tr.crossfade.take())
        };
        Self::abort_next_state(prev_next);
        if let Some(xf) = prev_xf {
            xf.outgoing_bass_duck.reset();
            xf.outgoing.stop();
        }
    }

    fn maybe_spawn_outro_analysis(&self, track_id: u64) {
        if !self.eq_params.dsp().smart_crossfade() {
            return;
        }
        let expected_gen = self.load_gen.load(Ordering::Acquire);
        let job = {
            let mut act_guard = lock_unpoisoned(&self.active);
            let Some(ref mut act) = *act_guard else {
                return;
            };
            if act.track_id != track_id || act.outro_analyzed {
                return;
            }
            let Some(ref path) = act.cached_path else {
                return;
            };
            if act.duration_secs <= 0.0 {
                return;
            }
            if act.duration_secs < MIN_TRACK_DURATION_SECS {
                act.outro_analyzed = true;
                act.outro_trim_secs = 0.0;
                return;
            }
            act.outro_analyzed = true;
            (path.clone(), act.duration_secs)
        };
        let (path, dur) = job;
        let engine = self.clone();
        self.rt.spawn(async move {
            let cancel_gen = engine.load_gen.clone();
            let cancel_dsp = engine.eq_params.dsp().clone();
            let Ok((trim, cancelled)) = tokio::task::spawn_blocking(move || {
                let is_cancelled = || {
                    cancel_gen.load(Ordering::Acquire) != expected_gen
                        || !cancel_dsp.smart_crossfade()
                };
                let trim = analyze_file_outro_trim(&path, dur, &is_cancelled);
                (trim, is_cancelled())
            })
            .await
            else {
                return;
            };
            if let Some(ref mut act) = *lock_unpoisoned(&engine.active) {
                if act.track_id == track_id {
                    if cancelled {
                        act.outro_analyzed = false;
                    } else if engine.load_gen.load(Ordering::Acquire) == expected_gen {
                        act.outro_trim_secs = trim;
                    }
                }
            }
        });
    }

    fn try_claim_auto_advance(
        &self,
        client: &SoundCloudClient,
        req: &PlayTrackRequest,
    ) -> Option<u64> {
        let claimed = {
            let mut tr = lock_unpoisoned(&self.transition);
            match tr.auto_advanced.as_ref() {
                Some(adv)
                    if adv.track_id == req.track_id
                        && adv.at.elapsed() < Duration::from_secs(AUTO_ADVANCE_TTL_SECS) =>
                {
                    tr.auto_advanced.take()
                }
                _ => None,
            }
        }?;
        if self.active_track_id() != Some(req.track_id) {
            return None;
        }
        let fallback_dur = (req.duration_hint_ms as f64) / 1000.0;
        {
            let mut act_guard = lock_unpoisoned(&self.active);
            if let Some(ref mut act) = *act_guard {
                if act.track_id == req.track_id {
                    if fallback_dur > act.duration_secs && !claimed.quality.is_preview() {
                        act.duration_secs = fallback_dur;
                        self.store_snap_dur(act.duration_secs);
                    }
                    act.prefer_hq = req.prefer_hq;
                    act.cache_limit_mb = req.cache_limit_mb;
                    act.client = Some(client.clone());
                }
            }
        }
        self.maybe_spawn_outro_analysis(req.track_id);
        self.clear_loading_if(claimed.generation);
        let _ = self.event_tx.send(AppEvent::TrackLoadReady {
            generation: claimed.generation,
            quality: claimed.quality,
        });
        (self.repaint_notify)();
        Some(claimed.generation)
    }

    fn emit_auto_advance_event(&self) {
        if self.window_hidden.load(Ordering::Acquire) {
            if let Some(ref tx) = *lock_unpoisoned(&self.bg_tx) {
                let _ = tx.send(BgAction::AudioEnded);
            }
        } else {
            let _ = self.event_tx.send(AppEvent::AudioEnded);
            (self.repaint_notify)();
        }
    }

    fn transition_remaining_wall_secs(&self) -> Option<f64> {
        if !self.has_track.load(Ordering::Relaxed) {
            return None;
        }
        let smart_xf = self.eq_params.dsp().smart_crossfade();
        let (dur, base_off, outro_trim) = {
            let act = lock_unpoisoned(&self.active);
            let a = act.as_ref()?;
            (
                a.duration_secs,
                a.base_offset_secs,
                if smart_xf { a.outro_trim_secs } else { 0.0 },
            )
        };
        if dur <= 0.0 {
            return None;
        }
        let cand_end = effective_end_secs(dur, outro_trim);
        let eff_end = if base_off >= cand_end - 1.0 {
            dur
        } else {
            cand_end
        };
        let pos = *lock_unpoisoned(&self.position_secs);
        let spd = *lock_unpoisoned(&self.speed);
        Some(((eff_end - pos).max(0.0)) / f64::from(spd.max(0.1)))
    }

    fn transition_tick_interval(&self, base_ms: u64) -> u64 {
        let xf_running = lock_unpoisoned(&self.transition).crossfade.is_some();
        if xf_running {
            return CROSSFADE_TICK_MS;
        }
        let is_playing = self.snap_has_track.load(Ordering::Acquire)
            && self.snap_is_playing.load(Ordering::Acquire);
        if !is_playing {
            return base_ms.max(WATCHER_IDLE_INTERVAL_MS);
        }
        if let Some(rem) = self.transition_remaining_wall_secs() {
            let xf_secs = self.eq_params.dsp().crossfade_secs();
            if near_transition(rem, xf_secs) {
                return NEAR_END_TICK_MS;
            }
        }
        let sleep_soon = if self.sleep_armed.load(Ordering::Acquire) {
            let rem = self.track_remaining_wall_secs();
            lock_unpoisoned(&self.sleep)
                .status(Instant::now(), rem)
                .and_then(|s| s.remaining_secs)
                .is_some_and(|r| r <= SLEEP_FADE_SECS + 2.0)
        } else {
            false
        };
        if sleep_soon {
            return NEAR_END_TICK_MS;
        }
        base_ms
    }

    fn step_crossfade(&self) {
        let progress = {
            let tr = lock_unpoisoned(&self.transition);
            tr.crossfade.as_ref().map(|xf| {
                let dur = xf.duration_secs.max(0.05);
                let t = (xf.started_at.elapsed().as_secs_f64() / dur).clamp(0.0, 1.0) as f32;
                let out_empty = xf.outgoing.empty();
                (t, out_empty)
            })
        };
        let Some((t, out_empty)) = progress else {
            return;
        };
        let base_vol = *lock_unpoisoned(&self.volume);
        if t >= 1.0 || out_empty {
            let finished = lock_unpoisoned(&self.transition).crossfade.take();
            if let Some(xf) = finished {
                xf.outgoing_bass_duck.reset();
                xf.outgoing.stop();
            }
            if let Some(ref p) = *lock_unpoisoned(&self.player) {
                p.set_volume(base_vol);
            }
        } else {
            let in_vol = (base_vol * crossfade_gain(t)).clamp(0.0, 1.0);
            let out_vol = (base_vol * crossfade_gain(1.0 - t)).clamp(0.0, 1.0);
            let duck_t = if self.eq_params.dsp().smart_crossfade() {
                t
            } else {
                0.0
            };
            if let Some(ref p) = *lock_unpoisoned(&self.player) {
                p.set_volume(in_vol);
            }
            if let Some(ref xf) = lock_unpoisoned(&self.transition).crossfade {
                xf.outgoing.set_volume(out_vol);
                xf.outgoing_bass_duck.set_progress(duck_t);
            }
        }
    }

    fn commit_appended_metadata(
        &self,
        next: PreparedNext,
        decoded_secs: Option<f64>,
        applied_seek_secs: f64,
        bass_duck: Arc<BassDuckControl>,
        wall_secs: f64,
    ) {
        let track_id = next.hint.track_id;
        let client = lock_unpoisoned(&self.active)
            .as_ref()
            .and_then(|a| a.client.clone());
        let fallback_dur = (next.hint.duration_ms as f64) / 1000.0;
        let dur = if next.quality.is_preview() {
            decoded_secs.unwrap_or(30.0)
        } else {
            decoded_secs.unwrap_or(fallback_dur).max(fallback_dur)
        };
        let spd = *lock_unpoisoned(&self.speed);
        let song_pos =
            (applied_seek_secs + wall_secs * f64::from(spd.max(0.01))).clamp(0.0, dur.max(0.0));
        let generation = self.load_gen.fetch_add(1, Ordering::AcqRel) + 1;
        self.suppress_ended();
        self.abort_active_live();
        let now_playing = lock_unpoisoned(&self.player)
            .as_ref()
            .is_some_and(|p| !p.is_paused() && !p.empty());
        *lock_unpoisoned(&self.active) = Some(ActiveSource {
            track_id,
            cached_path: Some(next.path),
            duration_secs: dur,
            base_offset_secs: applied_seek_secs,
            last_wall_pos_secs: wall_secs,
            prefer_hq: next.hint.prefer_hq,
            cache_limit_mb: next.hint.cache_limit_mb,
            client,
            live: None,
            outro_trim_secs: 0.0,
            outro_analyzed: false,
        });
        *lock_unpoisoned(&self.position_secs) = song_pos;
        self.store_snap_pos(song_pos);
        self.store_snap_dur(dur);
        self.snap_is_playing.store(now_playing, Ordering::Release);
        self.has_track.store(true, Ordering::Relaxed);
        self.snap_has_track.store(true, Ordering::Release);
        self.ended_notified.store(false, Ordering::Relaxed);
        {
            let mut tr = lock_unpoisoned(&self.transition);
            tr.active_bass_duck = Some(bass_duck);
            tr.auto_advanced = Some(AutoAdvanced {
                track_id,
                generation,
                quality: next.quality,
                at: Instant::now(),
            });
        }
        self.maybe_spawn_outro_analysis(track_id);
        self.emit_auto_advance_event();
    }

    fn transition_tick(&self, song_pos_secs: f64, playing: bool) {
        self.step_crossfade();

        // Check if a gapless-appended source just became the active track on `self.player`.
        let player_queue_info = {
            let g = lock_unpoisoned(&self.player);
            g.as_ref().map(|p| (p.len(), p.get_pos().as_secs_f64()))
        };
        if let Some((plen, wall_secs)) = player_queue_info {
            if plen <= 1 {
                let appended = {
                    let mut tr = lock_unpoisoned(&self.transition);
                    if matches!(tr.next, NextState::Appended { .. }) {
                        match std::mem::take(&mut tr.next) {
                            NextState::Appended {
                                next,
                                decoded_secs,
                                applied_seek_secs,
                                bass_duck,
                                ..
                            } => Some((next, decoded_secs, applied_seek_secs, bass_duck)),
                            _ => None,
                        }
                    } else {
                        None
                    }
                };
                if let Some((next, decoded_secs, applied_seek_secs, bass_duck)) = appended {
                    self.commit_appended_metadata(
                        next,
                        decoded_secs,
                        applied_seek_secs,
                        bass_duck,
                        wall_secs,
                    );
                    return;
                }
            }
        }

        if !playing || self.sleep_end_of_track_armed() {
            return;
        }

        let (for_track, dur, base_off, raw_outro_trim) = {
            let act = lock_unpoisoned(&self.active);
            let Some(ref a) = *act else {
                return;
            };
            (
                a.track_id,
                a.duration_secs,
                a.base_offset_secs,
                a.outro_trim_secs,
            )
        };
        if dur <= 0.0 {
            return;
        }

        let dsp = self.eq_params.dsp();
        let xf_secs = dsp.crossfade_secs();
        let smart_xf = dsp.smart_crossfade();
        let enabled = dsp.gapless() || xf_secs >= 0.05;
        if !enabled {
            return;
        }

        let outro_trim = if smart_xf { raw_outro_trim } else { 0.0 };
        let cand_end = effective_end_secs(dur, outro_trim);
        let (eff_end, active_trim) = if base_off >= cand_end - 1.0 {
            (dur, 0.0)
        } else {
            (cand_end, (dur - cand_end).max(0.0))
        };
        let spd_f = f64::from((*lock_unpoisoned(&self.speed)).max(0.1));
        let effective_remaining = ((eff_end - song_pos_secs).max(0.0)) / spd_f;
        let actual_remaining = ((dur - song_pos_secs).max(0.0)) / spd_f;
        let smart_outro_trimmed = smart_xf && active_trim >= SMART_OUTRO_MIN_TRIM_SECS;

        let provider = lock_unpoisoned(&self.next_provider).clone();
        let hint = provider.and_then(|f| f());
        let Some(hint) = hint else {
            let stale = {
                let mut tr = lock_unpoisoned(&self.transition);
                if matches!(tr.next, NextState::Appended { .. }) {
                    NextState::Idle
                } else {
                    std::mem::take(&mut tr.next)
                }
            };
            Self::abort_next_state(stale);
            return;
        };

        let (is_idle, is_ready) = {
            let mut tr = lock_unpoisoned(&self.transition);
            let mismatch = tr.next.for_track().is_some_and(|ft| ft != for_track)
                || (!matches!(tr.next, NextState::Appended { .. })
                    && tr.next.next_id().is_some_and(|nid| nid != hint.track_id));
            let stale = if mismatch {
                std::mem::take(&mut tr.next)
            } else {
                NextState::Idle
            };
            let idle = matches!(tr.next, NextState::Idle);
            let ready = matches!(tr.next, NextState::Ready { .. });
            drop(tr);
            Self::abort_next_state(stale);
            (idle, ready)
        };

        match plan_smart_transition(
            enabled,
            is_idle,
            is_ready,
            effective_remaining,
            actual_remaining,
            xf_secs,
            smart_outro_trimmed,
        ) {
            TransitionStep::Wait => {}
            TransitionStep::Prefetch => {
                self.spawn_prefetch(for_track, hint);
            }
            TransitionStep::AppendGapless => {
                self.try_append_gapless_or_fade(for_track, actual_remaining);
            }
            TransitionStep::Crossfade(fade_secs) => {
                self.start_crossfade(for_track, fade_secs);
            }
        }
    }

    fn spawn_prefetch(&self, for_track: u64, hint: NextTrackHint) {
        let fallback_dur = (hint.duration_ms as f64) / 1000.0;
        if let Some(cached) = self.cache.resolve_valid_cached(hint.track_id) {
            let next_id = hint.track_id;
            let quality = self.cache.read_quality(next_id);
            if !self.eq_params.dsp().smart_crossfade() {
                lock_unpoisoned(&self.transition).next = NextState::Ready {
                    for_track,
                    next: PreparedNext {
                        hint,
                        path: cached,
                        quality,
                        intro_skip_secs: 0.0,
                    },
                };
                return;
            }
            let expected_gen = self.load_gen.load(Ordering::Acquire);
            lock_unpoisoned(&self.transition).next = NextState::Analyzing {
                for_track,
                next_id,
            };
            let engine = self.clone();
            let scan_path = cached.clone();
            self.rt.spawn(async move {
                let cancel_gen = engine.load_gen.clone();
                let cancel_dsp = engine.eq_params.dsp().clone();
                let cancel_tr = engine.transition.clone();
                let intro_skip_secs = tokio::task::spawn_blocking(move || {
                    let is_cancelled = || {
                        cancel_gen.load(Ordering::Acquire) != expected_gen
                            || !cancel_dsp.smart_crossfade()
                            || cancel_tr.try_lock().is_ok_and(|tr| {
                                !matches!(
                                    tr.next,
                                    NextState::Analyzing {
                                        for_track: ft,
                                        next_id: nid,
                                    } if ft == for_track && nid == next_id
                                )
                            })
                    };
                    analyze_file_intro_skip(&scan_path, &is_cancelled)
                })
                .await
                .unwrap_or(0.0);
                let mut tr = lock_unpoisoned(&engine.transition);
                if matches!(
                    tr.next,
                    NextState::Analyzing {
                        for_track: ft,
                        next_id: nid,
                    } if ft == for_track && nid == next_id
                ) {
                    tr.next = NextState::Ready {
                        for_track,
                        next: PreparedNext {
                            hint,
                            path: cached,
                            quality,
                            intro_skip_secs,
                        },
                    };
                }
            });
            return;
        }
        // If `hint.track_id` is currently streaming to disk (e.g. Repeat-One), wait for it to finish.
        if get_live(hint.track_id).is_some() {
            return;
        }
        let Some(client) = lock_unpoisoned(&self.active)
            .as_ref()
            .and_then(|a| a.client.clone())
        else {
            return;
        };

        let seq = self.prefetch_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let part_path = self
            .cache
            .part_path(hint.track_id, 1_000_000_000u64.saturating_add(seq));
        let final_path = self.cache.track_path(hint.track_id);
        let live_guard = register_live(hint.track_id, part_path.clone());
        let live_ref = live_guard.live.clone();
        let Ok(sink) = DiskStreamSink::create(part_path.clone(), live_ref.clone()) else {
            let _ = std::fs::remove_file(&part_path);
            lock_unpoisoned(&self.transition).next = NextState::Failed {
                for_track,
                next_id: hint.track_id,
            };
            return;
        };
        let sink = Arc::new(sink);

        lock_unpoisoned(&self.transition).next = NextState::Fetching {
            for_track,
            next_id: hint.track_id,
            abort: live_ref.clone(),
        };

        let engine = self.clone();
        self.rt.spawn(async move {
            let res = client
                .stream_track_from_offset(
                    hint.track_id,
                    hint.prefer_hq,
                    0.0,
                    fallback_dur,
                    sink.as_ref(),
                )
                .await;
            match res {
                Ok(outcome) if outcome.is_complete_from_zero && !live_ref.is_aborted() => {
                    live_guard.complete();
                    if sink.finalize_to(&final_path).is_ok() {
                        engine.cache.write_quality(hint.track_id, outcome.quality);
                        let cache = engine.cache.clone();
                        let limit_mb = hint.cache_limit_mb;
                        let scan_path = final_path.clone();
                        let expected_gen = engine.load_gen.load(Ordering::Acquire);
                        let smart_xf = engine.eq_params.dsp().smart_crossfade();
                        let cancel_gen = engine.load_gen.clone();
                        let cancel_dsp = engine.eq_params.dsp().clone();
                        let cancel_live = live_ref.clone();
                        let intro_skip_secs = tokio::task::spawn_blocking(move || {
                            let skip = if smart_xf
                                && cancel_gen.load(Ordering::Acquire) == expected_gen
                                && !cancel_live.is_aborted()
                            {
                                let is_cancelled = || {
                                    cancel_gen.load(Ordering::Acquire) != expected_gen
                                        || cancel_live.is_aborted()
                                        || !cancel_dsp.smart_crossfade()
                                };
                                analyze_file_intro_skip(&scan_path, &is_cancelled)
                            } else {
                                0.0
                            };
                            cache.enforce_limit(limit_mb, Some(for_track));
                            skip
                        })
                        .await
                        .unwrap_or(0.0);
                        let mut tr = lock_unpoisoned(&engine.transition);
                        if matches!(
                            tr.next,
                            NextState::Fetching {
                                for_track: ft,
                                next_id: nid,
                                ..
                            } if ft == for_track && nid == hint.track_id
                        ) {
                            tr.next = NextState::Ready {
                                for_track,
                                next: PreparedNext {
                                    hint,
                                    path: final_path,
                                    quality: outcome.quality,
                                    intro_skip_secs,
                                },
                            };
                        }
                        return;
                    }
                    let _ = std::fs::remove_file(&part_path);
                }
                _ => {
                    drop(live_guard);
                    let _ = std::fs::remove_file(&part_path);
                }
            }
            let mut tr = lock_unpoisoned(&engine.transition);
            if matches!(
                tr.next,
                NextState::Fetching {
                    for_track: ft,
                    next_id: nid,
                    ..
                } if ft == for_track && nid == hint.track_id
            ) {
                tr.next = NextState::Failed {
                    for_track,
                    next_id: hint.track_id,
                };
            }
        });
    }

    fn try_append_gapless_or_fade(&self, for_track: u64, remaining: f64) {
        let (prepared, active_fmt) = {
            let mut tr = lock_unpoisoned(&self.transition);
            let next = match std::mem::take(&mut tr.next) {
                NextState::Ready {
                    for_track: ft,
                    next,
                } if ft == for_track => Some(next),
                other => {
                    tr.next = other;
                    None
                }
            };
            (next, tr.active_format)
        };
        let Some(next) = prepared else {
            return;
        };

        let fallback_dur = (next.hint.duration_ms as f64) / 1000.0;
        let intro_skip = if self.eq_params.dsp().smart_crossfade() {
            next.intro_skip_secs
        } else {
            0.0
        };
        let built = build_cached_source(&next.path, self.eq_params.clone(), intro_skip);
        let Ok(built_src) = built else {
            let _ = std::fs::remove_file(&next.path);
            let _ = std::fs::remove_file(self.cache.quality_path(next.hint.track_id));
            lock_unpoisoned(&self.transition).next = NextState::Failed {
                for_track,
                next_id: next.hint.track_id,
            };
            return;
        };
        let (source, decoded_secs, applied_seek_secs, next_fmt, bass_duck) = (
            built_src.source,
            built_src.duration_secs,
            built_src.applied_seek_secs,
            built_src.format,
            built_src.bass_duck,
        );
        if is_poisoned_preview_cache(fallback_dur, decoded_secs) {
            drop(source);
            let _ = std::fs::remove_file(&next.path);
            let _ = std::fs::remove_file(self.cache.quality_path(next.hint.track_id));
            lock_unpoisoned(&self.transition).next = NextState::Failed {
                for_track,
                next_id: next.hint.track_id,
            };
            return;
        }

        // Format mismatch (e.g. 44.1 kHz MP3 -> 48 kHz Opus): use a short mixer crossfade instead
        // of appending onto the same Player queue.
        if active_fmt.is_some_and(|af| af != next_fmt) {
            drop(source);
            lock_unpoisoned(&self.transition).next = NextState::Ready { for_track, next };
            if remaining <= FORMAT_SWITCH_FADE_SECS {
                self.start_crossfade(for_track, remaining.clamp(0.05, FORMAT_SWITCH_FADE_SECS));
            }
            return;
        }

        if self.active_track_id() != Some(for_track) {
            return;
        }

        let immediate = {
            let guard = lock_unpoisoned(&self.player);
            if let Some(ref p) = *guard {
                let was_empty = p.empty();
                p.append(source);
                Some(was_empty || p.len() <= 1)
            } else {
                None
            }
        };
        let Some(already_switched) = immediate else {
            return;
        };
        lock_unpoisoned(&self.transition).active_format = Some(next_fmt);
        if already_switched {
            self.commit_appended_metadata(next, decoded_secs, applied_seek_secs, bass_duck, 0.0);
        } else {
            lock_unpoisoned(&self.transition).next = NextState::Appended {
                for_track,
                next,
                decoded_secs,
                applied_seek_secs,
                bass_duck,
            };
        }
    }

    fn start_crossfade(&self, for_track: u64, fade_secs: f64) {
        let prepared = {
            let mut tr = lock_unpoisoned(&self.transition);
            match std::mem::take(&mut tr.next) {
                NextState::Ready {
                    for_track: ft,
                    next,
                } if ft == for_track => Some(next),
                other => {
                    tr.next = other;
                    None
                }
            }
        };
        let Some(next) = prepared else {
            return;
        };

        let fallback_dur = (next.hint.duration_ms as f64) / 1000.0;
        let speed = *lock_unpoisoned(&self.speed);
        let intro_skip = if self.eq_params.dsp().smart_crossfade() {
            next.intro_skip_secs
        } else {
            0.0
        };
        let built =
            self.build_player_from_file_for_crossfade(&next.path, speed, 0.0, intro_skip);
        let Ok(bp) = built else {
            let _ = std::fs::remove_file(&next.path);
            let _ = std::fs::remove_file(self.cache.quality_path(next.hint.track_id));
            lock_unpoisoned(&self.transition).next = NextState::Failed {
                for_track,
                next_id: next.hint.track_id,
            };
            return;
        };
        let (incoming, decoded_dur, applied_seek, fmt, incoming_duck) = (
            bp.player,
            bp.duration_secs,
            bp.applied_seek_secs,
            bp.format,
            bp.bass_duck,
        );
        if is_poisoned_preview_cache(fallback_dur, decoded_dur) {
            incoming.stop();
            let _ = std::fs::remove_file(&next.path);
            let _ = std::fs::remove_file(self.cache.quality_path(next.hint.track_id));
            lock_unpoisoned(&self.transition).next = NextState::Failed {
                for_track,
                next_id: next.hint.track_id,
            };
            return;
        }

        if self.active_track_id() != Some(for_track) {
            incoming.stop();
            return;
        }

        let next_track_id = next.hint.track_id;
        let client = lock_unpoisoned(&self.active)
            .as_ref()
            .and_then(|a| a.client.clone());
        let dur = if next.quality.is_preview() {
            decoded_dur.unwrap_or(30.0)
        } else {
            decoded_dur.unwrap_or(fallback_dur).max(fallback_dur)
        };
        let generation = self.load_gen.fetch_add(1, Ordering::AcqRel) + 1;
        self.suppress_ended();
        self.abort_active_live();

        let now_playing = !incoming.is_paused() && !incoming.empty();
        let old_player = {
            let mut g = lock_unpoisoned(&self.player);
            let old = g.take();
            *g = Some(incoming);
            old
        };
        let prev_xf = {
            let mut tr = lock_unpoisoned(&self.transition);
            tr.active_format = Some(fmt);
            let outgoing_bass_duck = tr
                .active_bass_duck
                .replace(incoming_duck)
                .unwrap_or_default();
            tr.auto_advanced = Some(AutoAdvanced {
                track_id: next_track_id,
                generation,
                quality: next.quality,
                at: Instant::now(),
            });
            let prev = tr.crossfade.take();
            if let Some(outgoing) = old_player {
                tr.crossfade = Some(CrossfadeRamp {
                    outgoing,
                    outgoing_bass_duck,
                    started_at: Instant::now(),
                    duration_secs: fade_secs.max(0.05),
                });
            }
            prev
        };
        if let Some(xf) = prev_xf {
            xf.outgoing_bass_duck.reset();
            xf.outgoing.stop();
        }

        *lock_unpoisoned(&self.active) = Some(ActiveSource {
            track_id: next_track_id,
            cached_path: Some(next.path),
            duration_secs: dur,
            base_offset_secs: applied_seek,
            last_wall_pos_secs: 0.0,
            prefer_hq: next.hint.prefer_hq,
            cache_limit_mb: next.hint.cache_limit_mb,
            client,
            live: None,
            outro_trim_secs: 0.0,
            outro_analyzed: false,
        });
        *lock_unpoisoned(&self.position_secs) = applied_seek;
        self.store_snap_pos(applied_seek);
        self.store_snap_dur(dur);
        self.snap_is_playing.store(now_playing, Ordering::Release);
        self.has_track.store(true, Ordering::Relaxed);
        self.snap_has_track.store(true, Ordering::Release);
        self.ended_notified.store(false, Ordering::Relaxed);
        self.maybe_spawn_outro_analysis(next_track_id);
        self.step_crossfade();
        self.emit_auto_advance_event();
    }

    fn build_player_from_file_for_crossfade(
        &self,
        path: &std::path::Path,
        target_speed: f32,
        initial_vol: f32,
        initial_seek_secs: f64,
    ) -> Result<BuiltPlayer, String> {
        let mut file =
            File::open(path).map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
        let byte_len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let mut head = [0u8; 64];
        let n = file.read(&mut head).unwrap_or(0);
        file.seek(SeekFrom::Start(0))
            .map_err(|e| format!("Failed to rewind {}: {e}", path.display()))?;

        let opus = is_ogg_opus(&head[..n]);
        let mixer = lock_unpoisoned(&self.mixer).clone();
        create_player_from_reader_with_format(
            file,
            byte_len,
            true,
            opus,
            &mixer,
            initial_vol,
            target_speed,
            initial_seek_secs,
            self.eq_params.clone(),
            false,
        )
    }

    fn advance_on_empty(&self) -> bool {
        if self.consume_sleep_end_of_track() {
            return true;
        }
        let Some(for_track) = self.active_track_id() else {
            return false;
        };
        let ready = {
            let mut tr = lock_unpoisoned(&self.transition);
            match std::mem::take(&mut tr.next) {
                NextState::Ready {
                    for_track: ft,
                    next,
                } if ft == for_track => Some((next, None)),
                NextState::Appended {
                    for_track: ft,
                    next,
                    decoded_secs,
                    applied_seek_secs,
                    bass_duck,
                } if ft == for_track => Some((next, Some((decoded_secs, applied_seek_secs, bass_duck)))),
                other => {
                    tr.next = other;
                    None
                }
            }
        };
        let Some((next, maybe_appended)) = ready else {
            return false;
        };
        if let Some((decoded_secs, applied_seek_secs, bass_duck)) = maybe_appended {
            let not_empty = lock_unpoisoned(&self.player)
                .as_ref()
                .is_some_and(|p| !p.empty());
            if not_empty {
                self.commit_appended_metadata(next, decoded_secs, applied_seek_secs, bass_duck, 0.0);
                return true;
            }
        }

        let fallback_dur = (next.hint.duration_ms as f64) / 1000.0;
        let speed = *lock_unpoisoned(&self.speed);
        let vol = *lock_unpoisoned(&self.volume);
        let intro_skip = if self.eq_params.dsp().smart_crossfade() {
            next.intro_skip_secs
        } else {
            0.0
        };
        let Ok(bp) =
            self.build_player_from_file_for_crossfade(&next.path, speed, vol, intro_skip)
        else {
            let _ = std::fs::remove_file(&next.path);
            let _ = std::fs::remove_file(self.cache.quality_path(next.hint.track_id));
            return false;
        };
        let (player, decoded_dur, applied_seek, fmt, bass_duck) = (
            bp.player,
            bp.duration_secs,
            bp.applied_seek_secs,
            bp.format,
            bp.bass_duck,
        );
        if is_poisoned_preview_cache(fallback_dur, decoded_dur) {
            player.stop();
            let _ = std::fs::remove_file(&next.path);
            let _ = std::fs::remove_file(self.cache.quality_path(next.hint.track_id));
            return false;
        }

        let client = lock_unpoisoned(&self.active)
            .as_ref()
            .and_then(|a| a.client.clone());
        let dur = if next.quality.is_preview() {
            decoded_dur.unwrap_or(30.0)
        } else {
            decoded_dur.unwrap_or(fallback_dur).max(fallback_dur)
        };
        let generation = self.load_gen.fetch_add(1, Ordering::AcqRel) + 1;
        self.commit_player(
            generation,
            player,
            bass_duck,
            ActiveSource {
                track_id: next.hint.track_id,
                cached_path: Some(next.path),
                duration_secs: dur,
                base_offset_secs: applied_seek,
                last_wall_pos_secs: 0.0,
                prefer_hq: next.hint.prefer_hq,
                cache_limit_mb: next.hint.cache_limit_mb,
                client,
                live: None,
                outro_trim_secs: 0.0,
                outro_analyzed: false,
            },
            applied_seek,
        );
        {
            let mut tr = lock_unpoisoned(&self.transition);
            tr.active_format = Some(fmt);
            tr.auto_advanced = Some(AutoAdvanced {
                track_id: next.hint.track_id,
                generation,
                quality: next.quality,
                at: Instant::now(),
            });
        }
        self.emit_auto_advance_event();
        true
    }

    pub fn playback_speed(&self) -> f32 {
        *lock_unpoisoned(&self.speed)
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        let has_track = self.snap_has_track.load(Ordering::Acquire);
        if !has_track {
            return PlaybackSnapshot::default();
        }
        let is_playing = self.snap_is_playing.load(Ordering::Acquire);
        let position_secs = f64::from_bits(self.snap_pos_bits.load(Ordering::Acquire));
        let duration_secs = f64::from_bits(self.snap_dur_bits.load(Ordering::Acquire));

        PlaybackSnapshot {
            has_track,
            is_playing,
            position_secs,
            duration_secs,
        }
    }

    // [library] Starts playback at a restored session offset (from disk if cached/pinned, else stream).
    pub fn play_track_from_offset(
        &self,
        client: SoundCloudClient,
        req: PlayTrackRequest,
        offset_secs: f64,
    ) -> u64 {
        if !offset_secs.is_finite() || offset_secs <= 0.5 {
            return self.play_track(client, req);
        }
        self.cancel_all_transitions();
        let generation = self.load_gen.fetch_add(1, Ordering::AcqRel) + 1;
        self.loading_gen.store(generation, Ordering::Release);
        self.seek_gen.fetch_add(1, Ordering::AcqRel);
        *lock_unpoisoned(&self.pending_seek) = None;
        self.abort_active_live();

        let engine = self.clone();
        let fallback_duration = (req.duration_hint_ms as f64) / 1000.0;
        let clamped_offset = if fallback_duration > 0.0 {
            offset_secs.clamp(0.0, fallback_duration)
        } else {
            offset_secs.max(0.0)
        };

        self.rt.spawn(async move {
            engine.ensure_output_ready().await;
            if engine.abort_if_no_output_device(generation) {
                return;
            }

            if let Some(cached) = engine.cache.resolve_valid_cached(req.track_id) {
                let engine_clone = engine.clone();
                let path_clone = cached.clone();
                let speed = *lock_unpoisoned(&engine.speed);
                let res = tokio::task::spawn_blocking(move || {
                    engine_clone.build_player_from_file_at_offset(
                        &path_clone,
                        false,
                        speed,
                        clamped_offset,
                    )
                })
                .await
                .map_err(|e| format!("Audio decode join failed: {e}"))
                .and_then(|r| r);

                if engine.load_gen.load(Ordering::Acquire) != generation {
                    if let Ok(bp) = res {
                        bp.player.stop();
                    }
                    return;
                }
                if let Ok(bp) = res {
                    if !is_poisoned_preview_cache(fallback_duration, bp.duration_secs) {
                        let dur = bp
                            .duration_secs
                            .unwrap_or(fallback_duration)
                            .max(fallback_duration);
                        let quality = engine.cache.read_quality(req.track_id);
                        engine.commit_player(
                            generation,
                            bp.player,
                            bp.bass_duck,
                            ActiveSource {
                                track_id: req.track_id,
                                cached_path: Some(cached),
                                duration_secs: dur,
                                base_offset_secs: bp.applied_seek_secs,
                                last_wall_pos_secs: 0.0,
                                prefer_hq: req.prefer_hq,
                                cache_limit_mb: req.cache_limit_mb,
                                client: Some(client),
                                live: None,
                                outro_trim_secs: 0.0,
                                outro_analyzed: false,
                            },
                            bp.applied_seek_secs,
                        );
                        let _ = engine
                            .event_tx
                            .send(AppEvent::TrackLoadReady { generation, quality });
                        (engine.repaint_notify)();
                        return;
                    }
                    bp.player.stop();
                }
            }

            engine
                .stream_from_offset_pipeline(
                    client,
                    req.track_id,
                    clamped_offset,
                    fallback_duration,
                    req.prefer_hq,
                    req.cache_limit_mb,
                    false,
                    generation,
                )
                .await;
        });

        generation
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_and_offset_position_math_stays_exact() {
        let pos = advance_song_position(120.0, 0.0, 4.0, 1.5);
        assert!((pos - 126.0).abs() < 1e-6);

        let flat = advance_song_position(45.0, 10.0, 9.8, 1.0);
        assert!((flat - 45.0).abs() < 1e-6);
    }

    #[test]
    fn poisoned_preview_cache_detection_protects_fmp4_and_genuine_short_tracks() {
        assert!(is_poisoned_preview_cache(201.6, Some(30.02)));
        assert!(!is_poisoned_preview_cache(201.6, None));
        assert!(!is_poisoned_preview_cache(28.0, Some(28.0)));
        assert!(!is_poisoned_preview_cache(201.6, Some(201.6)));
    }

    fn make_test_engine(rt: tokio::runtime::Handle, cache_dir: PathBuf) -> AudioEngine {
        let (cmd_tx, _cmd_rx) = std::sync::mpsc::channel::<AudioThreadCmd>();
        let (event_tx, _event_rx) = crossbeam_channel::unbounded::<AppEvent>();
        let (silent_mixer, _silent_out) = rodio::mixer::mixer(
            NonZeroU16::new(2).unwrap(),
            NonZeroU32::new(48_000).unwrap(),
        );
        let eq_params = Arc::new(EqParams::default());
        eq_params.dsp().set_speed(1.0);
        let sleep_timer = SleepTimer::default();
        let sleep_armed = sleep_timer.armed_flag();

        AudioEngine {
            rt,
            player: Arc::new(Mutex::new(None)),
            mixer: Arc::new(Mutex::new(silent_mixer)),
            volume: Arc::new(Mutex::new(0.8)),
            speed: Arc::new(Mutex::new(1.0)),
            selected_device: Arc::new(Mutex::new(None)),
            eq_params,
            active: Arc::new(Mutex::new(None)),
            position_secs: Arc::new(Mutex::new(0.0)),
            pending_seek: Arc::new(Mutex::new(None)),
            has_track: Arc::new(AtomicBool::new(false)),
            snap_has_track: Arc::new(AtomicBool::new(false)),
            snap_is_playing: Arc::new(AtomicBool::new(false)),
            snap_pos_bits: Arc::new(AtomicU64::new(0.0f64.to_bits())),
            snap_dur_bits: Arc::new(AtomicU64::new(0.0f64.to_bits())),
            ended_notified: Arc::new(AtomicBool::new(false)),
            suppress_ended_until_ms: Arc::new(AtomicU64::new(0)),
            device_ready: Arc::new(AtomicBool::new(true)),
            device_error: Arc::new(AtomicBool::new(false)),
            device_reconnected: Arc::new(AtomicBool::new(false)),
            load_gen: Arc::new(AtomicU64::new(0)),
            loading_gen: Arc::new(AtomicU64::new(0)),
            seek_gen: Arc::new(AtomicU64::new(0)),
            audio_tx: cmd_tx,
            bg_tx: Arc::new(Mutex::new(None)),
            window_hidden: Arc::new(AtomicBool::new(false)),
            event_tx,
            repaint_notify: Arc::new(|| {}),
            cache: AudioCache::new(cache_dir),
            transition: Arc::new(Mutex::new(TransitionState::default())),
            next_provider: Arc::new(Mutex::new(None)),
            sleep: Arc::new(Mutex::new(sleep_timer)),
            sleep_armed,
            prefetch_seq: Arc::new(AtomicU64::new(0)),
        }
    }

    fn write_silent_mp3(path: &std::path::Path) {
        let mut mp3 = Vec::with_capacity(50 * 417);
        for _ in 0..50 {
            mp3.extend_from_slice(&[0xFF, 0xFB, 0x90, 0xC0]);
            mp3.resize(mp3.len() + 413, 0);
        }
        std::fs::write(path, mp3).unwrap();
    }

    #[test]
    fn paused_transition_tick_interval_returns_idle_near_track_end() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let tmp_dir = std::env::temp_dir().join(format!(
            "motly_opt08_idle_{}_{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mp3_path = tmp_dir.join("track.mp3");
        write_silent_mp3(&mp3_path);

        let engine = make_test_engine(rt.handle().clone(), tmp_dir.join("cache"));
        let bp = engine
            .build_player_from_file_at_offset(&mp3_path, false, 1.0, 0.0)
            .expect("must decode silent MP3 with single File::open + Seek");

        // Commit playing track positioned 0.45s before track end (rem = 0.45s).
        engine.commit_player(
            1,
            bp.player,
            bp.bass_duck,
            ActiveSource {
                track_id: 42,
                cached_path: Some(mp3_path.clone()),
                duration_secs: 200.0,
                base_offset_secs: 199.55,
                last_wall_pos_secs: 0.0,
                prefer_hq: false,
                cache_limit_mb: 512,
                client: None,
                live: None,
                outro_trim_secs: 0.0,
                outro_analyzed: true,
            },
            199.55,
        );

        assert!(engine.snapshot().is_playing);
        assert_eq!(
            engine.transition_tick_interval(WATCHER_INTERVAL_MS),
            NEAR_END_TICK_MS
        );

        // SleepMode::EndOfTrack fires at rem = 0.45s and pauses playback:
        // watcher must sleep WATCHER_IDLE_INTERVAL_MS instead of spinning at 100ms!
        engine.set_sleep_timer(Some(SleepMode::EndOfTrack));
        engine.sleep_timer_tick();
        assert!(!engine.snapshot().is_playing);
        assert!(!engine.sleep_armed.load(Ordering::Acquire));
        assert_eq!(
            engine.transition_tick_interval(WATCHER_INTERVAL_MS),
            WATCHER_IDLE_INTERVAL_MS
        );

        // Resuming near track end restores 100ms transition cadence; manual pause drops back to idle.
        engine.play();
        assert!(engine.snapshot().is_playing);
        assert_eq!(
            engine.transition_tick_interval(WATCHER_INTERVAL_MS),
            NEAR_END_TICK_MS
        );
        engine.pause();
        assert_eq!(
            engine.transition_tick_interval(WATCHER_INTERVAL_MS),
            WATCHER_IDLE_INTERVAL_MS
        );

        // Mid-track: 450ms while playing, 1500ms while paused.
        *lock_unpoisoned(&engine.position_secs) = 60.0;
        engine.store_snap_pos(60.0);
        engine.play();
        assert_eq!(
            engine.transition_tick_interval(WATCHER_INTERVAL_MS),
            WATCHER_INTERVAL_MS
        );
        engine.pause();
        assert_eq!(
            engine.transition_tick_interval(WATCHER_INTERVAL_MS),
            WATCHER_IDLE_INTERVAL_MS
        );

        engine.stop();
        let _ = std::fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn atomic_snapshot_and_sleep_status_are_consistent_and_lock_free() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let tmp_dir = std::env::temp_dir().join(format!(
            "motly_opt08_snap_{}_{}",
            std::process::id(),
            now_ms().wrapping_add(1)
        ));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mp3_path = tmp_dir.join("track.mp3");
        write_silent_mp3(&mp3_path);

        let engine = make_test_engine(rt.handle().clone(), tmp_dir.join("cache"));
        let empty_snap = engine.snapshot();
        assert!(!empty_snap.has_track);
        assert!(!empty_snap.is_playing);
        assert!(engine.sleep_status().is_none());

        let bp = engine
            .build_player_from_file_at_offset(&mp3_path, false, 1.0, 0.0)
            .unwrap();
        engine.commit_player(
            1,
            bp.player,
            bp.bass_duck,
            ActiveSource {
                track_id: 77,
                cached_path: Some(mp3_path.clone()),
                duration_secs: 180.5,
                base_offset_secs: 12.25,
                last_wall_pos_secs: 0.0,
                prefer_hq: false,
                cache_limit_mb: 512,
                client: None,
                live: None,
                outro_trim_secs: 0.0,
                outro_analyzed: true,
            },
            12.25,
        );

        let s1 = engine.snapshot();
        assert!(s1.has_track);
        assert!(s1.is_playing);
        assert!((s1.position_secs - 12.25).abs() < 1e-6);
        assert!((s1.duration_secs - 180.5).abs() < 1e-6);

        assert!(!engine.toggle_pause());
        assert!(!engine.snapshot().is_playing);
        assert!(engine.toggle_pause());
        assert!(engine.snapshot().is_playing);

        // Hold all engine state Mutexes on a background thread and verify snapshot() +
        // disarmed sleep_status() complete immediately with zero Mutex acquisitions.
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (unlock_tx, unlock_rx) = std::sync::mpsc::channel();
        let eng_locked = engine.clone();
        let holder = std::thread::spawn(move || {
            let g_player = lock_unpoisoned(&eng_locked.player);
            let g_active = lock_unpoisoned(&eng_locked.active);
            let g_pos = lock_unpoisoned(&eng_locked.position_secs);
            let g_spd = lock_unpoisoned(&eng_locked.speed);
            let g_sleep = lock_unpoisoned(&eng_locked.sleep);
            let _ = locked_tx.send(());
            let _ = unlock_rx.recv_timeout(Duration::from_secs(2));
            drop((g_player, g_active, g_pos, g_spd, g_sleep));
        });
        locked_rx.recv().unwrap();

        let t0 = Instant::now();
        let lf_snap = engine.snapshot();
        let lf_sleep = engine.sleep_status();
        let elapsed = t0.elapsed();

        let _ = unlock_tx.send(());
        holder.join().unwrap();

        assert!(
            elapsed < Duration::from_millis(200),
            "snapshot() and disarmed sleep_status() must be lock-free (took {elapsed:?})"
        );
        assert!(lf_snap.has_track && lf_snap.is_playing);
        assert!((lf_snap.position_secs - 12.25).abs() < 1e-6);
        assert!((lf_snap.duration_secs - 180.5).abs() < 1e-6);
        assert!(lf_sleep.is_none());

        // Arming and cancelling sleep timer updates the lock-free armed flag synchronously.
        engine.set_sleep_timer(Some(SleepMode::Minutes(15)));
        assert!(engine.sleep_armed.load(Ordering::Acquire));
        assert!(engine.sleep_status().is_some());
        engine.set_sleep_timer(None);
        assert!(!engine.sleep_armed.load(Ordering::Acquire));
        assert!(engine.sleep_status().is_none());

        // Crossfade single-open + Seek path also decodes cleanly.
        let xf_bp = engine
            .build_player_from_file_for_crossfade(&mp3_path, 1.0, 0.5, 0.2)
            .expect("crossfade player build with Seek must succeed");
        xf_bp.player.stop();

        engine.stop();
        let stopped = engine.snapshot();
        assert!(!stopped.has_track);
        assert!(!stopped.is_playing);
        assert!(stopped.position_secs.abs() < 1e-6);
        assert!(stopped.duration_secs.abs() < 1e-6);

        let _ = std::fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn coalesce_audio_cmds_drains_duplicate_reconnects_and_preserves_switch_device() {
        let dev_state = Mutex::new(Some("Speakers".to_string()));
        let (tx, rx) = std::sync::mpsc::channel::<AudioThreadCmd>();
        tx.send(AudioThreadCmd::Reconnect).unwrap();
        tx.send(AudioThreadCmd::Reconnect).unwrap();
        tx.send(AudioThreadCmd::Reconnect).unwrap();
        let first = rx.recv().unwrap();
        let (wanted, is_reconn) = coalesce_audio_cmds(first, &rx, &dev_state);
        assert!(is_reconn);
        assert_eq!(wanted.as_deref(), Some("Speakers"));
        assert!(rx.try_recv().is_err(), "duplicate Reconnects must be drained");

        tx.send(AudioThreadCmd::Reconnect).unwrap();
        tx.send(AudioThreadCmd::SwitchDevice(Some("Bluetooth HFP".to_string())))
            .unwrap();
        tx.send(AudioThreadCmd::Reconnect).unwrap();
        let first2 = rx.recv().unwrap();
        let (wanted2, is_reconn2) = coalesce_audio_cmds(first2, &rx, &dev_state);
        assert!(!is_reconn2, "SwitchDevice must override queued Reconnects");
        assert_eq!(wanted2.as_deref(), Some("Bluetooth HFP"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn preferred_buffer_frames_avoids_tiny_hfp_buffers_and_clamps_to_driver_range() {
        let unknown = cpal::SupportedBufferSize::Unknown;
        assert_eq!(preferred_buffer_frames(8_000, &unknown), 600);
        assert_eq!(preferred_buffer_frames(16_000, &unknown), 1_200);
        assert_eq!(preferred_buffer_frames(44_100, &unknown), 3_308);
        assert_eq!(preferred_buffer_frames(48_000, &unknown), 3_600);
        assert_eq!(preferred_buffer_frames(96_000, &unknown), 7_200);
        assert_eq!(preferred_buffer_frames(192_000, &unknown), 14_400);

        let narrow_usb = cpal::SupportedBufferSize::Range { min: 256, max: 1024 };
        assert_eq!(preferred_buffer_frames(48_000, &narrow_usb), 1024);
        let strict_high = cpal::SupportedBufferSize::Range {
            min: 2048,
            max: 4096,
        };
        assert_eq!(preferred_buffer_frames(8_000, &strict_high), 2048);
    }

    #[test]
    fn play_track_without_output_device_emits_clear_failure_instead_of_frozen_player() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let tmp_dir = std::env::temp_dir().join(format!(
            "motly_no_dev_{}_{}",
            std::process::id(),
            now_ms().wrapping_add(7)
        ));
        let _ = std::fs::create_dir_all(&tmp_dir);

        let (event_tx, event_rx) = crossbeam_channel::unbounded::<AppEvent>();
        let mut engine = make_test_engine(rt.handle().clone(), tmp_dir.join("cache"));
        engine.device_ready.store(false, Ordering::Release);
        engine.device_error.store(true, Ordering::Release);
        engine.event_tx = event_tx;

        let client = SoundCloudClient::new(None, None).expect("SoundCloudClient");
        let gen1 = engine.play_track(
            client.clone(),
            PlayTrackRequest {
                track_id: 12345,
                duration_hint_ms: 180_000,
                prefer_hq: false,
                cache_limit_mb: 128,
            },
        );
        let ev1 = rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    if let Ok(ev) = event_rx.try_recv() {
                        return ev;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("TrackLoadFailed event must arrive")
        });
        match ev1 {
            AppEvent::TrackLoadFailed { generation, error } => {
                assert_eq!(generation, gen1);
                assert_eq!(error, NO_OUTPUT_DEVICE_ERR);
            }
            _ => panic!("expected TrackLoadFailed"),
        }
        assert!(!engine.snapshot().is_playing);
        assert_eq!(engine.loading_gen.load(Ordering::Acquire), 0);

        // Also verify play_track_from_offset (> 0.5s) fails cleanly when no output device exists.
        let gen2 = engine.play_track_from_offset(
            client,
            PlayTrackRequest {
                track_id: 12345,
                duration_hint_ms: 180_000,
                prefer_hq: false,
                cache_limit_mb: 128,
            },
            42.0,
        );
        let ev2 = rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    if let Ok(ev) = event_rx.try_recv() {
                        return ev;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("TrackLoadFailed event must arrive for offset play")
        });
        match ev2 {
            AppEvent::TrackLoadFailed { generation, error } => {
                assert_eq!(generation, gen2);
                assert_eq!(error, NO_OUTPUT_DEVICE_ERR);
            }
            _ => panic!("expected TrackLoadFailed"),
        }
        assert!(!engine.snapshot().is_playing);
        assert_eq!(engine.loading_gen.load(Ordering::Acquire), 0);

        let _ = std::fs::remove_dir_all(tmp_dir);
    }
}
