//! Zero-CPU background playback controller for when the window is hidden to System Tray.
//!
//! On Windows, `eframe 0.33` / `winit` must not receive `request_repaint()` while the HWND
//! is hidden (`SW_HIDE`), because Windows drops `WM_PAINT` on hidden windows and leaves
//! `eframe` trapped in `ControlFlow::Poll` (spinning 1 CPU core at 100%).
//!
//! Instead, whenever the window is hidden, `AudioEnded`, global media keys, and tray menu
//! commands route to this sleeping thread (`bg_rx.recv()` = 0.0% CPU idle), which drives
//! `AudioEngine` + `MediaController` directly and marks state dirty for instant UI sync
//! when the window is restored.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crossbeam_channel::{Receiver, Sender};

use crate::api::SoundCloudClient;
use crate::platform::desktop_lyrics::DesktopLyricsOverlay;
use crate::audio::engine::{AudioEngine, PlayTrackRequest};
use crate::audio::media_keys::{MediaAction, MediaController};
use crate::models::{AppEvent, RepeatMode, Track};
use crate::api::discover::{pick_radio_tracks, RADIO_FETCH_LIMIT}; // [discover]
use crate::api::smart_radio::{
    collect_excluded_song_signatures, compute_session_median_duration_ms, effective_artist_key,
    filter_fresh_preserving_spacing, is_cover_or_derivative, select_radio_seeds,
    SmartRadioRequest, TasteProfile, DEFAULT_SMART_BATCH_SIZE, MAX_EXCLUDED_HISTORY_SIGNATURES,
    RECENT_PLAY_WINDOW_SECS,
}; // [smart-radio]

static PLAYING_NOW: AtomicBool = AtomicBool::new(false);

/// Returns `true` when playback or track buffering is active, allowing `MotlyRunner` to skip
/// `K32EmptyWorkingSet` while music is playing so active audio decoders never page-fault on HDDs.
pub fn is_headless_playing_global() -> bool {
    PLAYING_NOW.load(Ordering::Acquire)
}

/// Updates the global playback-active flag mirrored from UI frames and headless transitions.
pub fn set_headless_playing_global(active: bool) {
    PLAYING_NOW.store(active, Ordering::Release);
}

fn tracks_fingerprint<'a>(iter: impl IntoIterator<Item = &'a Track>) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut len: u64 = 0;
    for t in iter {
        len += 1;
        h ^= t.id.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ u64::from(t.liked);
        h = h.rotate_left(13).wrapping_mul(0x0100_0000_01b3);
    }
    h ^ len.rotate_left(32)
}

/// [smart-radio] Behavioral signal captured while the window is hidden to System Tray.
#[derive(Debug, Clone)]
pub struct TrayListenSignal {
    pub track: Track,
    pub listened_secs: f64,
    pub ended_naturally: bool,
    pub at_unix: u64,
}

#[derive(Debug, Clone)]
pub enum BgAction {
    AudioEnded,
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    SeekTo(f64),
    SeekRelative(f64),
}

impl From<MediaAction> for BgAction {
    fn from(a: MediaAction) -> Self {
        match a {
            MediaAction::Play => Self::Play,
            MediaAction::Pause => Self::Pause,
            MediaAction::Toggle => Self::Toggle,
            MediaAction::Next => Self::Next,
            MediaAction::Previous => Self::Previous,
            MediaAction::SeekTo(s) => Self::SeekTo(s),
            MediaAction::SeekRelative(d) => Self::SeekRelative(d),
        }
    }
}

#[derive(Debug, Clone)]
pub struct HeadlessSnapshot {
    pub queue_index: Option<usize>,
    pub active_load_gen: u64,
    pub is_buffering: bool,
    /// [discover] Autoplay Radio tracks appended while hidden (UI appends them to its queue).
    pub radio_appended: Vec<Track>,
}

#[derive(Default)]
struct SharedInner {
    queue: Vec<Track>,
    queue_fingerprint: u64,
    #[cfg(test)]
    queue_clone_count: u64,
    queue_index: Option<usize>,
    repeat: RepeatMode,
    prefer_hq: bool,
    cache_limit_mb: u64,
    active_load_gen: u64,
    is_buffering: bool,
    dirty: bool,
    // [discover]
    autoplay_radio: bool,
    radio_appended: Vec<Track>,
    radio_fetching: bool,
    radio_gen: u64,
    // [smart-radio]
    smart_radio: bool,
    taste_rev: u64,
    taste_snapshot: TasteProfile,
    recent_history: Vec<Track>,
    recent_fingerprint: u64,
    #[cfg(test)]
    history_clone_count: u64,
    track_started_at: Option<std::time::Instant>,
    pending_signals: Vec<TrayListenSignal>,
}

struct PendingRadioFetch {
    seed: Track,
    existing: std::collections::HashSet<u64>,
    smart_req: Option<SmartRadioRequest>,
    fetch_gen: u64,
}

impl SharedInner {
    fn invalidate_radio_fetch(&mut self) {
        self.radio_gen = self.radio_gen.wrapping_add(1);
        self.radio_fetching = false;
    }

    /// Updates `self.queue` only when track IDs actually changed; returns `true` on structural change.
    fn sync_queue(&mut self, queue: &[Track], fp: u64) -> bool {
        if self.queue.is_empty() && queue.is_empty() {
            self.queue_fingerprint = fp;
            return false;
        }
        if self.queue_fingerprint == fp
            && self.queue.len() == queue.len()
            && self
                .queue
                .iter()
                .zip(queue.iter())
                .all(|(a, b)| a.id == b.id && a.liked == b.liked)
        {
            return false;
        }
        if self.queue.len() == queue.len()
            && self.queue.iter().zip(queue.iter()).all(|(a, b)| a.id == b.id)
        {
            for (dst, src) in self.queue.iter_mut().zip(queue.iter()) {
                dst.liked = src.liked;
            }
            self.queue_fingerprint = fp;
            return false;
        }
        self.queue.clear();
        self.queue.extend_from_slice(queue);
        if queue.is_empty() && self.queue.capacity() > 64 {
            self.queue.shrink_to_fit();
        }
        self.queue_fingerprint = fp;
        #[cfg(test)]
        {
            self.queue_clone_count += 1;
        }
        true
    }

    fn sync_recent_history<'a, I>(&mut self, iter: I, fp: u64)
    where
        I: Iterator<Item = &'a Track> + Clone,
    {
        let count = iter.clone().count();
        if self.recent_history.is_empty() && count == 0 {
            self.recent_fingerprint = fp;
            return;
        }
        if self.recent_fingerprint == fp
            && self.recent_history.len() == count
            && self
                .recent_history
                .iter()
                .zip(iter.clone())
                .all(|(a, b)| a.id == b.id && a.liked == b.liked)
        {
            return;
        }
        if self.recent_history.len() == count
            && self
                .recent_history
                .iter()
                .zip(iter.clone())
                .all(|(a, b)| a.id == b.id)
        {
            for (dst, src) in self.recent_history.iter_mut().zip(iter) {
                dst.liked = src.liked;
            }
            self.recent_fingerprint = fp;
            return;
        }
        self.recent_history.clear();
        self.recent_history.extend(iter.cloned());
        if count == 0 && self.recent_history.capacity() > 32 {
            self.recent_history.shrink_to_fit();
        }
        self.recent_fingerprint = fp;
        #[cfg(test)]
        {
            self.history_clone_count += 1;
        }
    }

    fn begin_radio_fetch(&mut self) -> Option<PendingRadioFetch> {
        if !self.autoplay_radio || self.repeat != RepeatMode::Off || self.radio_fetching {
            return None;
        }
        let seed = self.queue_index.and_then(|i| self.queue.get(i)).cloned()?;
        self.radio_fetching = true;
        self.radio_gen = self.radio_gen.wrapping_add(1);
        let fetch_gen = self.radio_gen;

        let existing: std::collections::HashSet<u64> = self.queue.iter().map(|t| t.id).collect();
        let smart_req = if self.smart_radio {
            let now_unix = crate::library::unix_now();
            let seeds = select_radio_seeds(
                Some(&seed),
                &self.recent_history,
                &[],
                &[],
                &self.taste_snapshot,
                now_unix,
            );
            let recent_played_ids: std::collections::HashSet<u64> = self
                .recent_history
                .iter()
                .take(18)
                .filter(|t| {
                    self.taste_snapshot
                        .was_played_recently(t.id, now_unix, RECENT_PLAY_WINDOW_SECS)
                })
                .map(|t| t.id)
                .collect();
            let median_duration_ms = compute_session_median_duration_ms(
                Some(&seed),
                &self.recent_history,
                &self.taste_snapshot,
                now_unix,
            );
            let excluded_song_signatures = collect_excluded_song_signatures(
                &seeds,
                Some(&seed),
                self.queue.iter(),
                self.recent_history
                    .iter()
                    .take(MAX_EXCLUDED_HISTORY_SIGNATURES),
            );
            let primary_seed_is_derivative = is_cover_or_derivative(&seed.title);
            Some(SmartRadioRequest {
                seeds,
                taste: self.taste_snapshot.clone(),
                existing_queue_ids: existing.clone(),
                recent_played_ids,
                excluded_song_signatures,
                primary_seed_is_derivative,
                median_duration_ms,
                last_artist_key: effective_artist_key(&seed),
                batch_size: DEFAULT_SMART_BATCH_SIZE,
                now_unix,
            })
        } else {
            None
        };

        Some(PendingRadioFetch {
            seed,
            existing,
            smart_req,
            fetch_gen,
        })
    }

    fn finish_radio_fetch(
        &mut self,
        fetch_gen: u64,
        seed_id: u64,
        picked: Vec<Track>,
    ) -> Option<usize> {
        if self.radio_gen != fetch_gen {
            return None;
        }
        self.radio_fetching = false;
        if picked.is_empty() {
            return None;
        }
        if self.queue_index.and_then(|i| self.queue.get(i)).map(|t| t.id) != Some(seed_id) {
            return None;
        }
        let start = self.queue.len();
        self.queue.extend(picked.iter().cloned());
        self.queue_fingerprint = tracks_fingerprint(&self.queue);
        self.radio_appended.extend(picked);
        self.dirty = true;
        Some(start)
    }
}

#[derive(Clone)]
pub struct HeadlessController {
    inner: Arc<Mutex<SharedInner>>,
    has_pending_signals: Arc<AtomicBool>,
    audio: Option<AudioEngine>,
    pub tx: Sender<BgAction>,
}

impl HeadlessController {
    pub fn spawn(
        rt: tokio::runtime::Handle,
        client: SoundCloudClient,
        audio: AudioEngine,
        media: MediaController,
        event_tx: Sender<AppEvent>,
        window_hidden: Arc<AtomicBool>,
        wake_ui: Arc<dyn Fn() + Send + Sync>,
        desktop_lyrics: DesktopLyricsOverlay,
    ) -> Self {
        let (tx, rx): (Sender<BgAction>, Receiver<BgAction>) = crossbeam_channel::unbounded();
        let inner = Arc::new(Mutex::new(SharedInner::default()));
        let has_pending_signals = Arc::new(AtomicBool::new(false));
        let state = inner.clone();
        let signals_flag = has_pending_signals.clone();
        let audio_bg = audio.clone();

        let _ = std::thread::Builder::new()
            .name("bg-playback".into())
            .spawn(move || {
                while let Ok(action) = rx.recv() {
                    handle_bg_action(
                        action,
                        &state,
                        &signals_flag,
                        &rt,
                        &client,
                        &audio_bg,
                        &media,
                        &event_tx,
                        &window_hidden,
                        &wake_ui,
                        &desktop_lyrics,
                    );
                }
            });

        Self {
            inner,
            has_pending_signals,
            audio: Some(audio),
            tx,
        }
    }

    #[cfg(test)]
    fn new_detached() -> Self {
        let (tx, _rx) = crossbeam_channel::unbounded();
        Self {
            inner: Arc::new(Mutex::new(SharedInner::default())),
            has_pending_signals: Arc::new(AtomicBool::new(false)),
            audio: None,
            tx,
        }
    }

    /// Mirrors UI queue/settings into shared state so headless tray playback stays in sync,
    /// skipping deep `Vec<Track>` clones whenever the track ID sequence is unchanged.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_from_ui(
        &self,
        queue: &[Track],
        queue_index: Option<usize>,
        repeat: RepeatMode,
        prefer_hq: bool,
        cache_limit_mb: u64,
        active_load_gen: u64,
        is_buffering: bool,
    ) {
        if let Some(ref audio) = self.audio {
            set_headless_playing_global(audio.snapshot().is_playing || is_buffering);
        }
        let fp = tracks_fingerprint(queue);
        let next_track_id = queue_index.and_then(|i| queue.get(i)).map(|t| t.id);

        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let prev_track_id = g.queue_index.and_then(|i| g.queue.get(i)).map(|t| t.id);
        let queue_changed = g.sync_queue(queue, fp);
        if queue_changed || g.queue_index != queue_index || g.active_load_gen != active_load_gen {
            g.invalidate_radio_fetch();
        }
        if prev_track_id != next_track_id || g.active_load_gen != active_load_gen {
            g.track_started_at = next_track_id.map(|_| std::time::Instant::now());
        }
        g.queue_index = queue_index;
        g.repeat = repeat;
        g.prefer_hq = prefer_hq;
        g.cache_limit_mb = cache_limit_mb;
        g.active_load_gen = active_load_gen;
        g.is_buffering = is_buffering;
        g.dirty = false;
        g.radio_appended.clear();
        if g.radio_appended.capacity() > 32 {
            g.radio_appended.shrink_to_fit();
        }
    }

    /// Pulls any track changes performed while hidden in System Tray back into the UI.
    pub fn take_ui_sync(&self) -> Option<HeadlessSnapshot> {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !g.dirty {
            return None;
        }
        g.dirty = false;
        let radio_appended = std::mem::take(&mut g.radio_appended);
        Some(HeadlessSnapshot {
            queue_index: g.queue_index,
            active_load_gen: g.active_load_gen,
            is_buffering: g.is_buffering,
            radio_appended, // [discover]
        })
    }

    /// [discover] Mirrors the Autoplay Radio setting for tray (hidden-window) playback.
    pub fn set_autoplay_radio(&self, on: bool) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.autoplay_radio = on;
    }

    /// [smart-radio] Mirrors Smart Radio toggle, learned `TasteProfile`, and recent history into
    /// tray state without cloning `TasteProfile` or `Track`s when unchanged.
    pub fn sync_smart_radio<'a, I>(
        &self,
        enabled: bool,
        taste_rev: u64,
        taste: &TasteProfile,
        recent_history: I,
    ) where
        I: IntoIterator<Item = &'a Track>,
        I::IntoIter: Clone,
    {
        let iter = recent_history.into_iter();
        let fp = tracks_fingerprint(iter.clone());
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.smart_radio = enabled;
        if g.taste_rev != taste_rev {
            g.taste_snapshot = taste.clone();
            g.taste_rev = taste_rev;
        }
        g.sync_recent_history(iter, fp);
        if g.track_started_at.is_none() && g.queue_index.is_some() {
            g.track_started_at = Some(std::time::Instant::now());
        }
    }

    /// [smart-radio] Drains implicit listen/skip signals recorded while hidden to System Tray.
    /// Uses a lock-free `AtomicBool` fast path so visible UI frames incur 0 Mutex locks.
    pub fn take_smart_radio_signals(&self) -> Vec<TrayListenSignal> {
        if !self.has_pending_signals.load(Ordering::Acquire) {
            return Vec::new();
        }
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let out = std::mem::take(&mut g.pending_signals);
        self.has_pending_signals.store(false, Ordering::Release);
        out
    }

    // [audio]
    /// Builds a lock-light callback reading the mirrored queue so `AudioEngine` can pre-buffer
    /// and gaplessly / crossfade-advance to the next track both in foreground and System Tray.
    pub fn next_provider(&self) -> crate::audio::gapless::NextProvider {
        let inner = self.inner.clone();
        Arc::new(move || {
            let g = inner.lock().unwrap_or_else(|e| e.into_inner());
            let idx = crate::audio::gapless::next_queue_index(g.queue.len(), g.queue_index, g.repeat)?;
            let track = g.queue.get(idx)?;
            Some(crate::audio::gapless::NextTrackHint {
                track_id: track.id,
                duration_ms: track.duration_ms,
                prefer_hq: g.prefer_hq,
                cache_limit_mb: g.cache_limit_mb,
            })
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_bg_action(
    action: BgAction,
    state: &Arc<Mutex<SharedInner>>,
    has_pending_signals: &Arc<AtomicBool>,
    rt: &tokio::runtime::Handle,
    client: &SoundCloudClient,
    audio: &AudioEngine,
    media: &MediaController,
    _event_tx: &Sender<AppEvent>,
    _window_hidden: &Arc<AtomicBool>,
    wake_ui: &Arc<dyn Fn() + Send + Sync>,
    desktop_lyrics: &DesktopLyricsOverlay,
) {
    match action {
        BgAction::Play => {
            audio.play();
            let snap = audio.snapshot();
            set_headless_playing_global(snap.is_playing);
            media.set_playback(true, snap.position_secs);
            desktop_lyrics.sync_headless_playback(snap.position_secs, snap.is_playing, audio.playback_speed());
        }
        BgAction::Pause => {
            state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .invalidate_radio_fetch();
            audio.pause();
            set_headless_playing_global(false);
            let snap = audio.snapshot();
            media.set_playback(false, snap.position_secs);
            desktop_lyrics.sync_headless_playback(snap.position_secs, false, audio.playback_speed());
        }
        BgAction::Toggle => {
            let snap = audio.snapshot();
            if snap.has_track {
                let now_playing = audio.toggle_pause();
                if !now_playing {
                    state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .invalidate_radio_fetch();
                }
                set_headless_playing_global(now_playing);
                media.set_playback(now_playing, snap.position_secs);
                desktop_lyrics.sync_headless_playback(snap.position_secs, now_playing, audio.playback_speed());
            } else {
                play_index_locked(state, 0, client, audio, media, rt, desktop_lyrics);
            }
        }
        BgAction::SeekTo(secs) => {
            state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .invalidate_radio_fetch();
            audio.seek_async(client.clone(), secs);
            let snap = audio.snapshot();
            media.set_playback(snap.is_playing, secs);
            desktop_lyrics.sync_headless_playback(secs.max(0.0), snap.is_playing, audio.playback_speed());
        }
        BgAction::SeekRelative(delta) => {
            state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .invalidate_radio_fetch();
            let snap = audio.snapshot();
            let target = (snap.position_secs + delta).max(0.0);
            audio.seek_async(client.clone(), target);
            media.set_playback(snap.is_playing, target);
            desktop_lyrics.sync_headless_playback(target, snap.is_playing, audio.playback_speed());
        }
        BgAction::Next => {
            record_tray_listen_locked(state, has_pending_signals, audio, false);
            let next_idx = {
                let g = state.lock().unwrap_or_else(|e| e.into_inner());
                if g.queue.is_empty() {
                    None
                } else {
                    match g.queue_index {
                        Some(i) if i + 1 < g.queue.len() => Some(i + 1),
                        _ => Some(0),
                    }
                }
            };
            if let Some(idx) = next_idx {
                play_index_locked(state, idx, client, audio, media, rt, desktop_lyrics);
            }
        }
        BgAction::AudioEnded => {
            record_tray_listen_locked(state, has_pending_signals, audio, true);
            let next_idx = {
                let g = state.lock().unwrap_or_else(|e| e.into_inner());
                if g.queue.is_empty() {
                    None
                } else if g.repeat == RepeatMode::One {
                    g.queue_index
                } else {
                    match g.queue_index {
                        Some(i) if i + 1 < g.queue.len() => Some(i + 1),
                        _ if g.repeat == RepeatMode::All => Some(0),
                        _ => None,
                    }
                }
            };
            if let Some(idx) = next_idx {
                play_index_locked(state, idx, client, audio, media, rt, desktop_lyrics);
            } else {
                set_headless_playing_global(false);
                // [discover] Non-blocking Autoplay Radio when the queue ends while hidden to tray.
                spawn_autoplay_radio(state, rt, client, audio, media, wake_ui, desktop_lyrics);
            }
        }
        BgAction::Previous => {
            let snap = audio.snapshot();
            if snap.position_secs > 3.0 {
                state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .invalidate_radio_fetch();
                audio.seek_async(client.clone(), 0.0);
                media.set_playback(snap.is_playing, 0.0);
                desktop_lyrics.sync_headless_playback(0.0, snap.is_playing, audio.playback_speed());
                return;
            }
            record_tray_listen_locked(state, has_pending_signals, audio, false);
            let prev_idx = {
                let g = state.lock().unwrap_or_else(|e| e.into_inner());
                if g.queue.is_empty() {
                    None
                } else {
                    match g.queue_index {
                        Some(i) if i > 0 => Some(i - 1),
                        _ => Some(g.queue.len() - 1),
                    }
                }
            };
            if let Some(idx) = prev_idx {
                play_index_locked(state, idx, client, audio, media, rt, desktop_lyrics);
            }
        }
    }
}

fn record_tray_listen_locked(
    state: &Arc<Mutex<SharedInner>>,
    has_pending_signals: &AtomicBool,
    audio: &AudioEngine,
    ended_naturally: bool,
) {
    let snap_pos = audio.snapshot().position_secs.max(0.0);
    let now_unix = crate::library::unix_now();
    let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
    let Some(track) = g.queue_index.and_then(|i| g.queue.get(i)).cloned() else {
        return;
    };
    let elapsed = g
        .track_started_at
        .take()
        .map(|t| t.elapsed().as_secs_f64())
        .unwrap_or(snap_pos);
    let listened_secs = if ended_naturally {
        (track.duration_ms as f64 / 1000.0).max(elapsed)
    } else {
        elapsed.max(snap_pos)
    };
    g.taste_snapshot
        .record_listen(&track, listened_secs, ended_naturally, now_unix);
    g.taste_rev = 0;
    if ended_naturally || listened_secs >= 20.0 {
        g.recent_history.retain(|t| t.id != track.id);
        g.recent_history.insert(0, track.clone());
        g.recent_history.truncate(MAX_EXCLUDED_HISTORY_SIGNATURES);
        g.recent_fingerprint = tracks_fingerprint(&g.recent_history);
    }
    if g.pending_signals.len() < 128 {
        g.pending_signals.push(TrayListenSignal {
            track,
            listened_secs,
            ended_naturally,
            at_unix: now_unix,
        });
        has_pending_signals.store(true, Ordering::Release);
    }
}

fn play_index_locked(
    state: &Arc<Mutex<SharedInner>>,
    idx: usize,
    client: &SoundCloudClient,
    audio: &AudioEngine,
    media: &MediaController,
    rt: &tokio::runtime::Handle,
    desktop_lyrics: &DesktopLyricsOverlay,
) {
    let (track, prefer_hq, cache_limit_mb) = {
        let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(track) = g.queue.get(idx).cloned() else {
            return;
        };
        g.invalidate_radio_fetch();
        g.queue_index = Some(idx);
        g.is_buffering = true;
        g.dirty = true;
        g.track_started_at = Some(std::time::Instant::now());
        (track, g.prefer_hq, g.cache_limit_mb)
    };

    set_headless_playing_global(true);
    desktop_lyrics.on_headless_track_changed(rt, &track, 0.0, true, audio.playback_speed());
    media.set_metadata(&track.title, &track.artist, track.duration_ms as f64 / 1000.0);
    media.set_playback(true, 0.0);

    let gen = audio.play_track(
        client.clone(),
        PlayTrackRequest {
            track_id: track.id,
            duration_hint_ms: track.duration_ms,
            prefer_hq,
            cache_limit_mb,
        },
    );

    let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
    g.active_load_gen = gen;
}

/// [discover] / [smart-radio] Non-blocking Autoplay Radio for tray playback: spawns the async
/// Smart Radio / `/related` fetch on Tokio so `bg-playback` responds to media keys in `0ms`,
/// guarded by `radio_fetching` + `radio_gen` so manual track changes supersede stale results.
fn spawn_autoplay_radio(
    state: &Arc<Mutex<SharedInner>>,
    rt: &tokio::runtime::Handle,
    client: &SoundCloudClient,
    audio: &AudioEngine,
    media: &MediaController,
    wake_ui: &Arc<dyn Fn() + Send + Sync>,
    desktop_lyrics: &DesktopLyricsOverlay,
) {
    let Some(PendingRadioFetch {
        seed,
        existing,
        smart_req,
        fetch_gen,
    }) = state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .begin_radio_fetch()
    else {
        return;
    };

    let state_cl = state.clone();
    let client_cl = client.clone();
    let audio_cl = audio.clone();
    let media_cl = media.clone();
    let wake_cl = wake_ui.clone();
    let lyrics_cl = desktop_lyrics.clone();
    let rt_cl = rt.clone();

    rt.spawn(async move {
        let seed_id = seed.id;
        let picked = if let Some(req) = smart_req {
            match client_cl.fetch_smart_radio_tracks(&req).await {
                Ok(ranked) => {
                    filter_fresh_preserving_spacing(ranked, &existing, effective_artist_key(&seed))
                }
                Err(_) => Vec::new(),
            }
        } else {
            match client_cl.fetch_related_tracks(seed_id, RADIO_FETCH_LIMIT).await {
                Ok(candidates) => pick_radio_tracks(candidates, &existing),
                Err(_) => Vec::new(),
            }
        };

        let start = state_cl
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .finish_radio_fetch(fetch_gen, seed_id, picked);
        if let Some(idx) = start {
            play_index_locked(&state_cl, idx, &client_cl, &audio_cl, &media_cl, &rt_cl, &lyrics_cl);
            wake_cl();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_track(id: u64) -> Track {
        let raw: crate::api::catalog::RawTrackDto = serde_json::from_value(serde_json::json!({
            "id": id,
            "title": format!("Track {id}"),
            "user": { "id": id * 10, "username": format!("Artist {id}") },
            "duration": 180_000
        }))
        .expect("raw track");
        crate::api::catalog::map_raw_track(raw, false).expect("track")
    }

    #[test]
    fn queue_sync_dedupes_unchanged_tracks_and_updates_likes_in_place() {
        let hc = HeadlessController::new_detached();
        let mut q = vec![mk_track(10), mk_track(20), mk_track(30)];

        hc.sync_from_ui(&q, Some(0), RepeatMode::Off, true, 512, 1, false);
        assert_eq!(hc.inner.lock().unwrap().queue_clone_count, 1);

        // Repeated syncs with different scalar settings must NOT re-clone the Vec<Track>.
        for gen in 1..=10 {
            hc.sync_from_ui(&q, Some(1), RepeatMode::All, false, 256, gen, true);
        }
        assert_eq!(hc.inner.lock().unwrap().queue_clone_count, 1);

        // Flipping `liked` in place updates booleans without cloning `Track` strings.
        q[1].liked = true;
        hc.sync_from_ui(&q, Some(1), RepeatMode::Off, true, 512, 10, false);
        {
            let g = hc.inner.lock().unwrap();
            assert_eq!(g.queue_clone_count, 1);
            assert!(g.queue[1].liked);
        }

        // Appending a new track triggers exactly one fresh clone.
        q.push(mk_track(40));
        hc.sync_from_ui(&q, Some(1), RepeatMode::Off, true, 512, 11, false);
        {
            let g = hc.inner.lock().unwrap();
            assert_eq!(g.queue_clone_count, 2);
            assert_eq!(g.queue.len(), 4);
        }
    }

    #[test]
    fn smart_radio_sync_dedupes_unchanged_taste_and_history() {
        let hc = HeadlessController::new_detached();
        let taste = TasteProfile::default();
        let mut hist = vec![mk_track(1), mk_track(2)];

        hc.sync_smart_radio(true, 1, &taste, &hist);
        assert_eq!(hc.inner.lock().unwrap().history_clone_count, 1);

        // Unchanged revision + history performs zero clones.
        hc.sync_smart_radio(true, 1, &taste, &hist);
        assert_eq!(hc.inner.lock().unwrap().history_clone_count, 1);

        // In-place like change updates without reallocating history tracks.
        hist[0].liked = true;
        hc.sync_smart_radio(true, 1, &taste, &hist);
        {
            let g = hc.inner.lock().unwrap();
            assert_eq!(g.history_clone_count, 1);
            assert!(g.recent_history[0].liked);
        }

        // New history entry increments clone count once.
        hist.insert(0, mk_track(3));
        hc.sync_smart_radio(true, 2, &taste, &hist);
        assert_eq!(hc.inner.lock().unwrap().history_clone_count, 2);
    }

    #[test]
    fn radio_generation_guards_duplicate_and_stale_tray_fetches() {
        let mut inner = SharedInner {
            queue: vec![mk_track(100)],
            queue_index: Some(0),
            autoplay_radio: true,
            repeat: RepeatMode::Off,
            ..Default::default()
        };
        inner.queue_fingerprint = tracks_fingerprint(&inner.queue);

        let first = inner.begin_radio_fetch().expect("radio fetch starts");
        assert!(inner.radio_fetching);
        assert_eq!(first.seed.id, 100);
        // Duplicate AudioEnded while in-flight is suppressed.
        assert!(inner.begin_radio_fetch().is_none());

        // Manual Next/Prev/UI change invalidates the in-flight generation.
        inner.invalidate_radio_fetch();
        assert!(!inner.radio_fetching);

        // Stale network result is cleanly dropped.
        assert!(inner
            .finish_radio_fetch(first.fetch_gen, 100, vec![mk_track(200)])
            .is_none());
        assert_eq!(inner.queue.len(), 1);

        // Subsequent legitimate radio fetch succeeds and records `radio_appended` for UI sync.
        let second = inner.begin_radio_fetch().expect("fresh radio fetch starts");
        let start = inner
            .finish_radio_fetch(second.fetch_gen, 100, vec![mk_track(201), mk_track(202)])
            .expect("fresh radio fetch commits");
        assert_eq!(start, 1);
        assert!(!inner.radio_fetching);
        assert_eq!(inner.queue.len(), 3);
        assert_eq!(inner.radio_appended.len(), 2);
        assert!(inner.dirty);
    }

    #[test]
    fn fast_atomic_signal_drain_returns_empty_without_lock_until_signaled() {
        let hc = HeadlessController::new_detached();
        assert!(hc.take_smart_radio_signals().is_empty());

        {
            let mut g = hc.inner.lock().unwrap();
            g.pending_signals.push(TrayListenSignal {
                track: mk_track(7),
                listened_secs: 95.0,
                ended_naturally: true,
                at_unix: 1_700_000_000,
            });
            hc.has_pending_signals.store(true, Ordering::Release);
        }

        let drained = hc.take_smart_radio_signals();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].track.id, 7);
        assert!(!hc.has_pending_signals.load(Ordering::Acquire));
        assert!(hc.take_smart_radio_signals().is_empty());
    }

    #[test]
    fn tray_smart_radio_request_collects_excluded_canonical_signatures() {
        let mut seed = mk_track(50);
        seed.title = "Đoàn Thúy Trang - Tình Yêu Màu Nắng ft. BigDaddy (Official MV)".to_string();
        seed.artist = "Đoàn Thúy Trang".to_string();

        let mut hist_track = mk_track(51);
        hist_track.title = "Sơn Tùng M-TP - Nắng Ấm Xa Dần".to_string();
        hist_track.artist = "Sơn Tùng M-TP".to_string();

        let mut inner = SharedInner {
            queue: vec![seed],
            queue_index: Some(0),
            autoplay_radio: true,
            smart_radio: true,
            repeat: RepeatMode::Off,
            recent_history: vec![hist_track],
            ..Default::default()
        };
        inner.queue_fingerprint = tracks_fingerprint(&inner.queue);

        let pending = inner.begin_radio_fetch().expect("smart radio fetch");
        let smart = pending.smart_req.expect("smart_req populated");
        assert!(!smart.primary_seed_is_derivative);
        assert!(smart
            .excluded_song_signatures
            .contains("tình yêu màu nắng"));
        assert!(smart.excluded_song_signatures.contains("nắng ấm xa dần"));
        assert_eq!(smart.seeds[0].artist, "Đoàn Thúy Trang");
    }
}
