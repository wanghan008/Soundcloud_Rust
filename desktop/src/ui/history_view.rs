//! History (Recently Played) & Offline Downloads view (`NavTab::History`), plus the
//! `MotlyApp` glue methods that coordinate session restore, listening history, queue
//! power actions, playlist management and offline pinning.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Color32, ScrollArea, Sense, Ui, Vec2};

use crate::audio::{PlayTrackRequest, PlaybackSnapshot};
use crate::i18n::{added_to_queue_toast, tracks_count, tr, Language};
use crate::library::offline::{self, PinnedEntry};
use crate::library::queue_ops;
use crate::library::session::{repeat_to_u8, snapshot_queue, SessionSnapshot, SessionState};
use crate::library::strings::{
    added_to_playlist_toast, downloading_status, enqueued_many_toast, lib_tr, offline_stats_label,
    pin_done_toast, pin_failed_toast, pin_queued_toast, play_next_toast, playlist_created_toast,
    playlist_deleted_toast, playlist_liked_toast, playlist_op_failed_toast, playlist_renamed_toast,
    removed_downloads_toast, removed_from_playlist_toast,
};
use crate::library::{
    enqueue_write_deferred, flush_pending_writes, is_owned_by, push_ui_action, take_ui_actions,
    unix_now, with_ui_ctx_mut, LibraryDialog, LibraryEvent, LibraryState, LibraryUiAction,
};
use crate::models::{AppEvent, NavTab, Playlist, SettingsTab, ToastKind, Track};
use crate::ui::playlist_picker::{render_library_dialog, DialogOutcome};
use crate::ui::theme::{bold, regular, text_muted, text_primary, text_secondary};
use crate::ui::widgets::{
    chip_toggle, empty_state, paint_spinner, pill_button, track_row, virtual_rows_begin,
    virtual_rows_end,
};
use crate::ui::MotlyApp;

#[allow(clippy::too_many_arguments)]
pub fn render_history_tab(
    ui: &mut Ui,
    library: &mut LibraryState,
    current_id: Option<u64>,
    is_playing: bool,
    compact: bool,
    artwork: &mut crate::artwork::ArtworkCache,
    accent: Color32,
    time: f64,
    lang: Language,
) {
    let s = tr(lang);
    let ls = lib_tr(lang);
    let (dl_running, dl_waiting) = offline::activity();
    if dl_running {
        ui.ctx().request_repaint_after(Duration::from_millis(180));
    }

    ui.horizontal(|ui| {
        let recent_lbl = format!("{} ({})", ls.history_recent, library.history.entries.len());
        if chip_toggle(ui, &recent_lbl, !library.history_offline_tab, accent).clicked() {
            library.history_offline_tab = false;
        }
        let offline_lbl = format!("{} ({})", ls.history_offline, library.offline_entries.len());
        if chip_toggle(ui, &offline_lbl, library.history_offline_tab, accent).clicked() {
            library.history_offline_tab = true;
        }
        if dl_running {
            ui.add_space(8.0);
            let (sr, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            paint_spinner(ui.painter(), sr.center(), 6.5, time, accent);
            ui.label(
                egui::RichText::new(downloading_status(lang, dl_waiting))
                    .font(regular(12.0))
                    .color(text_secondary()),
            );
        }
    });
    ui.add_space(10.0);

    if library.history_offline_tab {
        render_offline_subtab(
            ui,
            &library.offline_entries,
            library.offline_total_bytes,
            current_id,
            is_playing,
            compact,
            artwork,
            accent,
            time,
            lang,
            s,
            ls,
        );
    } else {
        render_recent_subtab(
            ui,
            library,
            current_id,
            is_playing,
            compact,
            artwork,
            accent,
            time,
            lang,
            s,
            ls,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_recent_subtab(
    ui: &mut Ui,
    library: &LibraryState,
    current_id: Option<u64>,
    is_playing: bool,
    compact: bool,
    artwork: &mut crate::artwork::ArtworkCache,
    accent: Color32,
    time: f64,
    lang: Language,
    s: &crate::i18n::Strings,
    ls: &crate::library::strings::LibStrings,
) {
    let entries = &library.history.entries;
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(ls.history_recent)
                .font(bold(22.0))
                .color(text_primary()),
        );
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(tracks_count(lang, entries.len()))
                .font(regular(13.0))
                .color(text_muted()),
        );
        if !entries.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if pill_button(ui, ls.clear_history, false, accent).clicked() {
                    push_ui_action(LibraryUiAction::ClearHistory);
                }
                if pill_button(ui, ls.add_to_queue, false, accent).clicked() {
                    push_ui_action(LibraryUiAction::Enqueue(library.history.tracks()));
                }
                if pill_button(ui, ls.play_next, false, accent).clicked() {
                    push_ui_action(LibraryUiAction::PlayNext(library.history.tracks()));
                }
                if pill_button(ui, s.shuffle_btn, false, accent).clicked() {
                    push_ui_action(LibraryUiAction::PlayShuffled(library.history.tracks()));
                }
                if pill_button(ui, s.play_btn, true, accent).clicked() {
                    push_ui_action(LibraryUiAction::PlayList {
                        tracks: library.history.tracks(),
                        start: 0,
                    });
                }
            });
        }
    });
    ui.add_space(10.0);

    if entries.is_empty() {
        empty_state(ui, ls.history_empty_title, ls.history_empty_sub);
        return;
    }

    with_ui_ctx_mut(|c| c.history_rows = true);
    ScrollArea::vertical()
        .id_salt("motly_history_scroll")
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let rows = virtual_rows_begin(ui, viewport, entries.len(), compact);
            for (i, entry) in entries.iter().enumerate().skip(rows.start).take(rows.len()) {
                let t = &entry.track;
                let r = track_row(
                    ui,
                    ("hist_row", i, t.id),
                    i,
                    t,
                    current_id == Some(t.id),
                    is_playing,
                    false,
                    compact,
                    artwork,
                    accent,
                    time,
                    lang,
                );
                if r.play {
                    push_ui_action(LibraryUiAction::PlayList {
                        tracks: library.history.tracks(),
                        start: i,
                    });
                }
                if r.toggle_like {
                    push_ui_action(LibraryUiAction::ToggleLike {
                        track_id: t.id,
                        liked: !t.liked,
                    });
                }
                if r.enqueue {
                    push_ui_action(LibraryUiAction::Enqueue(vec![t.clone()]));
                }
                if let Some(aid) = r.open_artist {
                    push_ui_action(LibraryUiAction::OpenArtist(aid));
                }
            }
            virtual_rows_end(ui, entries.len(), &rows, compact);
            ui.add_space(20.0);
        });
    with_ui_ctx_mut(|c| c.history_rows = false);
}

#[allow(clippy::too_many_arguments)]
fn render_offline_subtab(
    ui: &mut Ui,
    entries: &[PinnedEntry],
    total_bytes: u64,
    current_id: Option<u64>,
    is_playing: bool,
    compact: bool,
    artwork: &mut crate::artwork::ArtworkCache,
    accent: Color32,
    time: f64,
    lang: Language,
    s: &crate::i18n::Strings,
    ls: &crate::library::strings::LibStrings,
) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(ls.history_offline)
                .font(bold(22.0))
                .color(text_primary()),
        );
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(offline_stats_label(lang, entries.len(), total_bytes))
                .font(regular(13.0))
                .color(text_muted()),
        );
        if !entries.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if pill_button(ui, ls.remove_all_downloads, false, accent).clicked() {
                    push_ui_action(LibraryUiAction::UnpinAll);
                }
                if pill_button(ui, s.shuffle_btn, false, accent).clicked() {
                    let tracks: Vec<Track> = entries.iter().map(|e| e.track.clone()).collect();
                    push_ui_action(LibraryUiAction::PlayShuffled(tracks));
                }
                if pill_button(ui, s.play_btn, true, accent).clicked() {
                    let tracks: Vec<Track> = entries.iter().map(|e| e.track.clone()).collect();
                    push_ui_action(LibraryUiAction::PlayList { tracks, start: 0 });
                }
            });
        }
    });
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(ls.offline_storage_sub)
            .font(regular(12.0))
            .color(text_secondary()),
    );
    ui.add_space(8.0);

    if entries.is_empty() {
        empty_state(ui, ls.offline_empty_title, ls.offline_empty_sub);
        return;
    }

    with_ui_ctx_mut(|c| c.offline_rows = true);
    ScrollArea::vertical()
        .id_salt("motly_offline_scroll")
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let rows = virtual_rows_begin(ui, viewport, entries.len(), compact);
            for (i, entry) in entries.iter().enumerate().skip(rows.start).take(rows.len()) {
                let t = &entry.track;
                let r = track_row(
                    ui,
                    ("off_row", i, t.id),
                    i,
                    t,
                    current_id == Some(t.id),
                    is_playing,
                    true,
                    compact,
                    artwork,
                    accent,
                    time,
                    lang,
                );
                if r.play {
                    let tracks: Vec<Track> = entries.iter().map(|e| e.track.clone()).collect();
                    push_ui_action(LibraryUiAction::PlayList { tracks, start: i });
                }
                if r.toggle_like {
                    push_ui_action(LibraryUiAction::ToggleLike {
                        track_id: t.id,
                        liked: !t.liked,
                    });
                }
                if r.remove {
                    push_ui_action(LibraryUiAction::Unpin(t.id));
                }
                if let Some(aid) = r.open_artist {
                    push_ui_action(LibraryUiAction::OpenArtist(aid));
                }
            }
            virtual_rows_end(ui, entries.len(), &rows, compact);
            ui.add_space(20.0);
        });
    with_ui_ctx_mut(|c| c.offline_rows = false);
}

const SESSION_PERIODIC_SECS: f64 = 15.0;
const SESSION_DEBOUNCE_SECS: f64 = 1.0;

impl MotlyApp {
    pub(super) fn init_library(&mut self) {
        self.library.init_paths(&self.cfg_path);
        offline::init(self.audio.cache.pinned_dir.clone());
        let (entries, total) = offline::snapshot();
        self.library.offline_entries = entries;
        self.library.offline_total_bytes = total;
        self.library.offline_rev = offline::revision();

        if cfg!(feature = "demo-capture") && std::env::var_os("MOTLY_DEMO_VIEW").is_some() {
            return;
        }

        if let Some(restored) =
            SessionState::load(&self.library.session_path).and_then(SessionState::into_restored)
        {
            self.queue = restored.queue;
            self.queue_index = restored.queue_index;
            self.shuffle = restored.shuffle;
            self.repeat = restored.repeat;
            self.library.pending_resume = restored.resume;
            self.library.last_track_id = self.current_track().map(|t| t.id);
            self.library.last_recorded_id = self.library.last_track_id;
            self.library.last_pos_secs = restored.resume.map(|(_, p)| p).unwrap_or(0.0);
            self.library.last_saved_pos = self.library.last_pos_secs;
            self.library.last_queue_sig = self.compute_queue_sig();
            if let Some(track) = self.current_track() {
                let pos = restored
                    .resume
                    .filter(|(id, _)| *id == track.id)
                    .map(|(_, p)| p)
                    .unwrap_or(0.0);
                self.media
                    .set_metadata(&track.title, &track.artist, track.duration_ms as f64 / 1000.0);
                self.media.set_playback(false, pos);
            }
            self.sync_headless();
        }
    }

    fn compute_queue_tracks_sig(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.queue.len().hash(&mut h);
        for t in &self.queue {
            t.id.hash(&mut h);
            t.liked.hash(&mut h);
        }
        h.finish()
    }

    fn compute_queue_sig(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.compute_queue_tracks_sig().hash(&mut h);
        self.queue_index.hash(&mut h);
        self.shuffle.hash(&mut h);
        repeat_to_u8(self.repeat).hash(&mut h);
        h.finish()
    }

    fn cached_session_queue(&mut self) -> Arc<Vec<Track>> {
        let tracks_sig = self.compute_queue_tracks_sig();
        if let Some((sig, ref arc)) = self.library.cached_queue {
            if sig == tracks_sig && arc.len() == self.queue.len() {
                return Arc::clone(arc);
            }
        }
        let arc = snapshot_queue(&self.queue);
        self.library.cached_queue = Some((tracks_sig, Arc::clone(&arc)));
        arc
    }

    fn effective_session_pos(&self, snap: &PlaybackSnapshot) -> f64 {
        if snap.has_track {
            snap.position_secs.max(0.0)
        } else if let Some((tid, pos)) = self.library.pending_resume {
            if self.current_track().is_some_and(|t| t.id == tid) {
                pos.max(0.0)
            } else {
                0.0
            }
        } else {
            0.0
        }
    }

    fn persist_history(&self) {
        if self.library.history_path.as_os_str().is_empty() {
            return;
        }
        let path = self.library.history_path.clone();
        let history = self.library.history.clone();
        enqueue_write_deferred(path, move || history.to_json().ok());
    }

    pub(super) fn record_history_track(&mut self, track: &Track) {
        self.library.history.record(track, unix_now());
        self.library.last_recorded_id = Some(track.id);
        self.persist_history();
    }

    fn write_session_pos(&mut self, pos_secs: f64) {
        if self.library.session_path.as_os_str().is_empty() {
            return;
        }
        let queue_arc = self.cached_session_queue();
        let snap = SessionSnapshot::from_arc(
            queue_arc,
            self.queue_index,
            pos_secs,
            self.shuffle,
            self.repeat,
        );
        let path = self.library.session_path.clone();
        enqueue_write_deferred(path, move || snap.to_json().ok());
        self.library.last_saved_pos = pos_secs;
        self.library.session_dirty_since = None;
    }

    pub(super) fn start_or_resume_queue(&mut self) {
        if self.queue.is_empty() {
            return;
        }
        let idx = self.queue_index.unwrap_or(0);
        if let Some((tid, pos)) = self.library.pending_resume.take() {
            if self.queue.get(idx).is_some_and(|t| t.id == tid) && pos > 0.5 {
                self.play_queue_at_offset(idx, pos);
                return;
            }
        }
        self.play_queue_at(idx);
    }

    pub(super) fn play_queue_at_offset(&mut self, index: usize, offset_secs: f64) {
        self.library.pending_resume = None;
        if offset_secs <= 0.5 {
            self.play_queue_at(index);
            return;
        }
        let Some(track) = self.queue.get(index).cloned() else {
            return;
        };
        self.queue_index = Some(index);
        self.is_buffering = true;
        self.current_quality = None;
        self.drag_seek_secs = None;
        self.last_media_playing = Some(true);

        self.media
            .set_metadata(&track.title, &track.artist, track.duration_ms as f64 / 1000.0);
        self.media.set_playback(true, offset_secs);

        self.active_load_gen = self.audio.play_track_from_offset(
            self.client.clone(),
            PlayTrackRequest {
                track_id: track.id,
                duration_hint_ms: track.duration_ms,
                prefer_hq: self.config.prefer_hq,
                cache_limit_mb: self.config.audio_cache_limit_mb,
            },
            offset_secs,
        );
        self.record_history_track(&track);
        self.sync_headless();
    }

    pub(super) fn on_library_play_started(&mut self, track: &Track) {
        self.library.pending_resume = None;
        self.record_history_track(track);
    }

    pub(super) fn on_library_seek(&mut self, secs: f64, has_track: bool) {
        let clamped = secs.max(0.0);
        if !has_track {
            if let Some(track) = self.current_track() {
                let dur = (track.duration_ms as f64 / 1000.0).max(clamped);
                let c = clamped.clamp(0.0, dur);
                self.library.pending_resume = (c >= 2.0).then_some((track.id, c));
            }
        }
        let now_inst = Instant::now();
        self.library.seek_target_pos = has_track.then_some((clamped, now_inst));
        self.library.last_pos_secs = clamped;
        self.library.last_saved_pos = clamped;
        self.library.session_dirty_since = Some(now_inst);
    }

    pub(super) fn on_library_like_changed(&mut self, track_id: u64, liked: bool) {
        if self.library.history.apply_like(track_id, liked) {
            self.persist_history();
        }
        offline::apply_like(track_id, liked);
    }

    pub(super) fn on_library_hide(&mut self) {
        let snap = self.audio.snapshot();
        let pos = self
            .library
            .seek_target_pos
            .map(|(target, _)| target)
            .unwrap_or_else(|| self.effective_session_pos(&snap));
        if self.library.session_dirty_since.is_some()
            || self.library.cached_queue.is_none()
            || (pos - self.library.last_saved_pos).abs() >= 0.25
        {
            self.write_session_pos(pos);
        }
    }

    pub(super) fn on_library_restore(&mut self) {
        if let Some(synced) = self.headless.take_ui_sync() {
            self.queue_index = synced.queue_index;
            self.active_load_gen = synced.active_load_gen;
            self.is_buffering = synced.is_buffering;
        }
        let snap = self.audio.snapshot();
        if (snap.is_playing || self.is_buffering)
            && self
                .current_track()
                .is_some_and(|t| self.library.last_recorded_id != Some(t.id))
        {
            if let Some(track) = self.current_track().cloned() {
                self.record_history_track(&track);
            }
        }
    }

    pub(super) fn save_library_session_on_exit(&mut self) {
        if self.library.exit_saved {
            flush_pending_writes();
            return;
        }
        if let Some(synced) = self.headless.take_ui_sync() {
            self.queue_index = synced.queue_index;
            self.active_load_gen = synced.active_load_gen;
            self.is_buffering = synced.is_buffering;
        }
        let snap = self.audio.snapshot();
        if (snap.is_playing || self.is_buffering)
            && self
                .current_track()
                .is_some_and(|t| self.library.last_recorded_id != Some(t.id))
        {
            if let Some(track) = self.current_track().cloned() {
                self.record_history_track(&track);
            }
        }
        let pos = if let Some((target, _)) = self.library.seek_target_pos {
            target
        } else if snap.has_track {
            snap.position_secs
        } else if self.current_track().map(|t| t.id) == self.library.last_track_id {
            self.library.last_pos_secs
        } else {
            self.effective_session_pos(&snap)
        };
        self.write_session_pos(pos);
        self.library.exit_saved = true;
        flush_pending_writes();
    }

    pub(super) fn prepare_library_frame(&mut self, snap: &mut PlaybackSnapshot) {
        let rev = offline::revision();
        if rev != self.library.offline_rev {
            self.library.offline_rev = rev;
            let (entries, total) = offline::snapshot();
            self.library.offline_entries = entries;
            self.library.offline_total_bytes = total;
        }

        let uid = self.user.as_ref().map(|u| u.id);
        let uname = self
            .user
            .as_ref()
            .map(|u| u.username.clone())
            .unwrap_or_default();
        let liked_pls: Vec<u64> = self
            .playlists
            .iter()
            .filter(|pl| !is_owned_by(pl, uid, &uname))
            .map(|pl| pl.id)
            .collect();
        let hist_len = self.library.history.entries.len();

        with_ui_ctx_mut(|c| {
            c.user_id = uid;
            c.user_name = uname;
            c.liked_playlists = liked_pls;
            c.row_playlist = None;
            c.history_rows = false;
            c.offline_rows = false;
            c.history_count = hist_len;
        });

        if !snap.has_track {
            if let Some(track) = self.current_track() {
                snap.duration_secs = track.duration_ms as f64 / 1000.0;
                if let Some((_, pos)) = self
                    .library
                    .pending_resume
                    .filter(|(tid, _)| *tid == track.id)
                {
                    snap.position_secs = pos;
                }
            }
        }
    }

    pub(super) fn finish_library_frame(
        &mut self,
        ctx: &egui::Context,
        now: f64,
        snap: &PlaybackSnapshot,
    ) -> bool {
        for action in take_ui_actions() {
            self.handle_library_ui_action(ctx, action);
        }

        if self.library.dialog.is_open() {
            let uid = self.user.as_ref().map(|u| u.id);
            let uname = self
                .user
                .as_ref()
                .map(|u| u.username.as_str())
                .unwrap_or("");
            let own: Vec<&Playlist> = self
                .playlists
                .iter()
                .filter(|pl| is_owned_by(pl, uid, uname))
                .collect();
            let outcome = render_library_dialog(
                ctx,
                &mut self.library.dialog,
                &own,
                self.accent_color,
                self.config.language,
            );
            self.handle_dialog_outcome(ctx, outcome);
        }

        if snap.is_playing || self.is_buffering {
            if let Some(track) = self
                .current_track()
                .filter(|t| self.library.last_recorded_id != Some(t.id))
                .cloned()
            {
                self.record_history_track(&track);
            }
        }

        let cur_tid = self.current_track().map(|t| t.id);
        let track_changed = cur_tid != self.library.last_track_id;
        if track_changed || !snap.has_track {
            self.library.seek_target_pos = None;
        } else if let Some((target, seek_at)) = self.library.seek_target_pos {
            if (snap.position_secs - target).abs() <= 2.0
                || seek_at.elapsed() >= Duration::from_secs(3)
            {
                self.library.seek_target_pos = None;
                self.library.last_pos_secs = snap.position_secs.max(0.0);
            }
        }

        let pos = self
            .library
            .seek_target_pos
            .map(|(target, _)| target)
            .unwrap_or_else(|| self.effective_session_pos(snap));
        let q_sig = self.compute_queue_sig();

        let just_paused = self.library.last_playing && !snap.is_playing;
        let jumped = cur_tid.is_some()
            && !track_changed
            && self.library.seek_target_pos.is_none()
            && (pos - self.library.last_pos_secs).abs() > 3.5;
        if q_sig != self.library.last_queue_sig {
            self.library.session_dirty_since = Some(Instant::now());
        }
        let periodic_due =
            snap.is_playing && (now - self.library.last_periodic_at) >= SESSION_PERIODIC_SECS;
        let debounce_window = Duration::from_secs_f64(SESSION_DEBOUNCE_SECS);
        let debounce_due = self
            .library
            .session_dirty_since
            .is_some_and(|t| t.elapsed() >= debounce_window);

        self.library.last_track_id = cur_tid;
        self.library.last_playing = snap.is_playing;
        self.library.last_pos_secs = pos;
        self.library.last_queue_sig = q_sig;

        if track_changed || just_paused || jumped || periodic_due || debounce_due {
            self.write_session_pos(pos);
            if periodic_due {
                self.library.last_periodic_at = now;
            }
        } else if let Some(dirty_at) = self.library.session_dirty_since {
            let rem = debounce_window.saturating_sub(dirty_at.elapsed());
            ctx.request_repaint_after(rem.max(Duration::from_millis(50)));
        }

        offline::activity().0
    }

    fn require_signed_in_for_playlists(&mut self, ctx: &egui::Context) -> bool {
        if self.user.is_some() {
            return true;
        }
        let msg = lib_tr(self.config.language).toast_signin_playlists;
        self.show_toast(ctx, ToastKind::Info, msg);
        self.now_playing_open = false;
        self.profile_view_open = false;
        self.active_tab = NavTab::Settings;
        self.settings_tab = SettingsTab::Account;
        false
    }

    fn enqueue_offline_pins(&mut self, ctx: &egui::Context, tracks: Vec<Track>) {
        let lang = self.config.language;
        let ls = lib_tr(lang);
        if tracks.is_empty() {
            self.show_toast(ctx, ToastKind::Info, ls.toast_nothing_to_download);
            return;
        }
        let (added, start_worker) = offline::enqueue(tracks);
        if added == 0 {
            self.show_toast(ctx, ToastKind::Info, ls.toast_already_offline);
            return;
        }
        self.show_toast(ctx, ToastKind::Info, pin_queued_toast(lang, added));
        if start_worker {
            let client = self.client.clone();
            let cache_dir = self.cache_dir.clone();
            let prefer_hq = self.config.prefer_hq;
            let tx = self.event_tx.clone();
            let wake = self.wake_ui_closure();
            let notify: Arc<dyn Fn(LibraryEvent) + Send + Sync> = Arc::new(move |ev| {
                let _ = tx.send(AppEvent::Library(ev));
                wake();
            });
            self.rt.spawn(async move {
                offline::run_worker(client, cache_dir, prefer_hq, notify).await;
            });
        }
    }

    fn handle_library_ui_action(&mut self, ctx: &egui::Context, action: LibraryUiAction) {
        let lang = self.config.language;
        let ls = lib_tr(lang);
        match action {
            LibraryUiAction::PlayNext(tracks) => {
                let Some(first) = tracks.first() else {
                    return;
                };
                let label = if tracks.len() == 1 {
                    play_next_toast(lang, &first.title)
                } else {
                    enqueued_many_toast(lang, tracks.len())
                };
                self.queue_index =
                    queue_ops::insert_after_current(&mut self.queue, self.queue_index, tracks);
                self.sync_headless();
                self.show_toast(ctx, ToastKind::Info, label);
            }
            LibraryUiAction::Enqueue(tracks) => {
                if tracks.is_empty() {
                    return;
                }
                let msg = if tracks.len() == 1 {
                    added_to_queue_toast(lang, &tracks[0].title)
                } else {
                    enqueued_many_toast(lang, tracks.len())
                };
                self.queue.extend(tracks);
                self.sync_headless();
                self.show_toast(ctx, ToastKind::Info, msg);
            }
            LibraryUiAction::PlayList { tracks, start } => {
                if !tracks.is_empty() {
                    let idx = start.min(tracks.len() - 1);
                    self.queue = tracks;
                    self.play_queue_at(idx);
                }
            }
            LibraryUiAction::PlayShuffled(tracks) => {
                if !tracks.is_empty() {
                    self.queue = tracks;
                    self.queue_index = None;
                    self.shuffle = true;
                    self.shuffle_upcoming_queue();
                    self.play_queue_at(0);
                }
            }
            LibraryUiAction::QueueMove { from, to } => {
                self.queue_index =
                    queue_ops::move_item(&mut self.queue, self.queue_index, from, to);
                self.sync_headless();
            }
            LibraryUiAction::QueuePlayNext(from) => {
                if let Some(title) = self.queue.get(from).map(|t| t.title.clone()) {
                    let to = queue_ops::play_next_target(self.queue_index, from);
                    self.queue_index =
                        queue_ops::move_item(&mut self.queue, self.queue_index, from, to);
                    self.sync_headless();
                    self.show_toast(ctx, ToastKind::Info, play_next_toast(lang, &title));
                }
            }
            LibraryUiAction::AddToPlaylist(tracks) => {
                if !tracks.is_empty() && self.require_signed_in_for_playlists(ctx) {
                    self.library.dialog = LibraryDialog::AddToPlaylist {
                        tracks,
                        new_title: String::new(),
                        private: false,
                    };
                }
            }
            LibraryUiAction::RemoveFromPlaylist {
                playlist_id,
                track_id,
            } => {
                if !self.require_signed_in_for_playlists(ctx) {
                    return;
                }
                let client = self.client.clone();
                let tx = self.event_tx.clone();
                let wake = self.wake_ui_closure();
                let session_mode = self.has_session_auth && self.config.oauth_token.is_none();
                self.rt.spawn(async move {
                    let ev = match client.remove_track_from_playlist(playlist_id, track_id).await {
                        Ok(track_count) => LibraryEvent::PlaylistTrackRemoved {
                            playlist_id,
                            track_id,
                            track_count,
                        },
                        Err(error) => LibraryEvent::OperationFailed {
                            error,
                            session_mode,
                        },
                    };
                    let _ = tx.send(AppEvent::Library(ev));
                    wake();
                });
            }
            LibraryUiAction::NewPlaylist => {
                if self.require_signed_in_for_playlists(ctx) {
                    self.library.dialog = LibraryDialog::CreatePlaylist {
                        title: String::new(),
                        private: false,
                    };
                }
            }
            LibraryUiAction::RenamePlaylist(playlist_id) => {
                if !self.require_signed_in_for_playlists(ctx) {
                    return;
                }
                let cur_title = self
                    .playlists
                    .iter()
                    .find(|p| p.id == playlist_id)
                    .map(|p| p.title.clone())
                    .unwrap_or_default();
                self.library.dialog = LibraryDialog::RenamePlaylist {
                    playlist_id,
                    title: cur_title,
                };
            }
            LibraryUiAction::DeletePlaylist(playlist_id) => {
                if !self.require_signed_in_for_playlists(ctx) {
                    return;
                }
                let cur_title = self
                    .playlists
                    .iter()
                    .find(|p| p.id == playlist_id)
                    .map(|p| p.title.clone())
                    .unwrap_or_default();
                self.library.dialog = LibraryDialog::ConfirmDelete {
                    playlist_id,
                    title: cur_title,
                };
            }
            LibraryUiAction::SetPlaylistLiked { playlist, liked } => {
                if !self.require_signed_in_for_playlists(ctx) {
                    return;
                }
                let Some(uid) = self.user.as_ref().map(|u| u.id) else {
                    return;
                };
                let pid = playlist.id;
                let client = self.client.clone();
                let tx = self.event_tx.clone();
                let wake = self.wake_ui_closure();
                let session_mode = self.has_session_auth && self.config.oauth_token.is_none();
                self.rt.spawn(async move {
                    let ev = match client.set_playlist_liked(uid, pid, liked).await {
                        Ok(()) => LibraryEvent::PlaylistLikeChanged { playlist, liked },
                        Err(error) => LibraryEvent::OperationFailed {
                            error,
                            session_mode,
                        },
                    };
                    let _ = tx.send(AppEvent::Library(ev));
                    wake();
                });
            }
            LibraryUiAction::Pin(tracks) => {
                self.enqueue_offline_pins(ctx, tracks);
            }
            LibraryUiAction::PinPlaylist {
                playlist_id,
                tracks,
                track_count,
            } => {
                if !tracks.is_empty() && tracks.len() >= track_count {
                    self.enqueue_offline_pins(ctx, tracks);
                } else {
                    let client = self.client.clone();
                    let tx = self.event_tx.clone();
                    let wake = self.wake_ui_closure();
                    self.rt.spawn(async move {
                        let ev = match client.fetch_playlist_tracks(playlist_id).await {
                            Ok(fetched) if !fetched.is_empty() => {
                                LibraryEvent::PinTracksFetched(fetched)
                            }
                            Ok(_) => LibraryEvent::PinTracksFetched(tracks),
                            Err(error) if tracks.is_empty() => LibraryEvent::OperationFailed {
                                error,
                                session_mode: false,
                            },
                            Err(_) => LibraryEvent::PinTracksFetched(tracks),
                        };
                        let _ = tx.send(AppEvent::Library(ev));
                        wake();
                    });
                }
            }
            LibraryUiAction::Unpin(track_id) => {
                if offline::unpin(track_id) {
                    self.show_toast(ctx, ToastKind::Info, ls.toast_download_removed);
                }
            }
            LibraryUiAction::UnpinAll => {
                let removed = offline::unpin_all();
                if removed > 0 {
                    self.show_toast(
                        ctx,
                        ToastKind::Info,
                        removed_downloads_toast(lang, removed),
                    );
                }
            }
            LibraryUiAction::ClearHistory => {
                self.library.history.clear();
                self.library.last_recorded_id = None;
                self.persist_history();
                self.show_toast(ctx, ToastKind::Info, ls.toast_history_cleared);
            }
            LibraryUiAction::RemoveFromHistory(track_id) => {
                if self.library.history.remove(track_id) {
                    if self.library.last_recorded_id == Some(track_id) {
                        self.library.last_recorded_id = None;
                    }
                    self.persist_history();
                }
            }
            LibraryUiAction::ToggleLike { track_id, liked } => {
                self.toggle_like(ctx, track_id, liked);
            }
            LibraryUiAction::OpenArtist(aid) => {
                self.open_profile(aid, false);
            }
            LibraryUiAction::OpenOffline => {
                self.now_playing_open = false;
                self.profile_view_open = false;
                self.active_tab = NavTab::History;
                self.library.history_offline_tab = true;
            }
        }
    }

    fn handle_dialog_outcome(&mut self, _ctx: &egui::Context, outcome: DialogOutcome) {
        let session_mode = self.has_session_auth && self.config.oauth_token.is_none();
        match outcome {
            DialogOutcome::Idle => {}
            DialogOutcome::Close => {
                self.library.dialog = LibraryDialog::Closed;
            }
            DialogOutcome::AddTo {
                playlist_id,
                tracks,
            } => {
                self.library.dialog = LibraryDialog::Closed;
                let ids: Vec<u64> = tracks.iter().map(|t| t.id).collect();
                let client = self.client.clone();
                let tx = self.event_tx.clone();
                let wake = self.wake_ui_closure();
                self.rt.spawn(async move {
                    let ev = match client.add_tracks_to_playlist(playlist_id, &ids).await {
                        Ok((_, track_count)) => LibraryEvent::PlaylistTracksAdded {
                            playlist_id,
                            tracks,
                            track_count,
                        },
                        Err(error) => LibraryEvent::OperationFailed {
                            error,
                            session_mode,
                        },
                    };
                    let _ = tx.send(AppEvent::Library(ev));
                    wake();
                });
            }
            DialogOutcome::Create {
                title,
                private,
                tracks,
            } => {
                self.library.dialog = LibraryDialog::Closed;
                let ids: Vec<u64> = tracks.iter().map(|t| t.id).collect();
                let added = tracks.len();
                let client = self.client.clone();
                let tx = self.event_tx.clone();
                let wake = self.wake_ui_closure();
                self.rt.spawn(async move {
                    let ev = match client.create_playlist(&title, &ids, private).await {
                        Ok(mut playlist) => {
                            if playlist.artwork_url.is_none() {
                                playlist.artwork_url =
                                    tracks.first().and_then(|t| t.artwork_url.clone());
                            }
                            if playlist.tracks.is_empty() && !tracks.is_empty() {
                                playlist.tracks = tracks;
                            }
                            LibraryEvent::PlaylistCreated {
                                playlist: Box::new(playlist),
                                added,
                            }
                        }
                        Err(error) => LibraryEvent::OperationFailed {
                            error,
                            session_mode,
                        },
                    };
                    let _ = tx.send(AppEvent::Library(ev));
                    wake();
                });
            }
            DialogOutcome::Rename { playlist_id, title } => {
                self.library.dialog = LibraryDialog::Closed;
                let client = self.client.clone();
                let tx = self.event_tx.clone();
                let wake = self.wake_ui_closure();
                self.rt.spawn(async move {
                    let ev = match client.rename_playlist(playlist_id, &title).await {
                        Ok(()) => LibraryEvent::PlaylistRenamed { playlist_id, title },
                        Err(error) => LibraryEvent::OperationFailed {
                            error,
                            session_mode,
                        },
                    };
                    let _ = tx.send(AppEvent::Library(ev));
                    wake();
                });
            }
            DialogOutcome::Delete { playlist_id } => {
                self.library.dialog = LibraryDialog::Closed;
                let client = self.client.clone();
                let tx = self.event_tx.clone();
                let wake = self.wake_ui_closure();
                self.rt.spawn(async move {
                    let ev = match client.delete_playlist(playlist_id).await {
                        Ok(()) => LibraryEvent::PlaylistDeleted { playlist_id },
                        Err(error) => LibraryEvent::OperationFailed {
                            error,
                            session_mode,
                        },
                    };
                    let _ = tx.send(AppEvent::Library(ev));
                    wake();
                });
            }
        }
    }

    pub(super) fn handle_library_event(&mut self, ctx: &egui::Context, ev: LibraryEvent) {
        let lang = self.config.language;
        let ls = lib_tr(lang);
        match ev {
            LibraryEvent::PinFailed { title, error } => {
                if error == "preview" {
                    self.show_toast(ctx, ToastKind::Info, ls.toast_preview_only);
                } else {
                    self.show_toast(
                        ctx,
                        ToastKind::Error,
                        pin_failed_toast(lang, &title, &error),
                    );
                }
            }
            LibraryEvent::PinBatchDone { ok, failed } => {
                let (entries, total) = offline::snapshot();
                self.library.offline_entries = entries;
                self.library.offline_total_bytes = total;
                self.library.offline_rev = offline::revision();
                if ok > 0 {
                    let kind = if failed == 0 {
                        ToastKind::Success
                    } else {
                        ToastKind::Info
                    };
                    self.show_toast(ctx, kind, pin_done_toast(lang, ok, failed));
                }
            }
            LibraryEvent::PinTracksFetched(tracks) => {
                self.enqueue_offline_pins(ctx, tracks);
            }
            LibraryEvent::PlaylistCreated { mut playlist, added } => {
                if let Some(ref u) = self.user {
                    if playlist.creator_id.is_none() {
                        playlist.creator_id = Some(u.id);
                    }
                    if playlist.creator.is_empty() || playlist.creator == "Unknown" {
                        playlist.creator = u.username.clone();
                    }
                }
                let title = playlist.title.clone();
                let pid = playlist.id;
                self.playlists.retain(|p| p.id != pid);
                self.playlists.insert(0, *playlist);
                self.show_toast(
                    ctx,
                    ToastKind::Success,
                    playlist_created_toast(lang, &title, added),
                );
            }
            LibraryEvent::PlaylistRenamed { playlist_id, title } => {
                for pl in self
                    .playlists
                    .iter_mut()
                    .chain(self.profile_playlists.iter_mut())
                    .chain(self.profile_selected_playlist.iter_mut())
                {
                    if pl.id == playlist_id {
                        pl.title = title.clone();
                    }
                }
                self.show_toast(
                    ctx,
                    ToastKind::Success,
                    playlist_renamed_toast(lang, &title),
                );
            }
            LibraryEvent::PlaylistDeleted { playlist_id } => {
                let title = self
                    .playlists
                    .iter()
                    .find(|p| p.id == playlist_id)
                    .map(|p| p.title.clone())
                    .unwrap_or_default();
                self.playlists.retain(|p| p.id != playlist_id);
                if self.selected_playlist_id == Some(playlist_id) {
                    self.selected_playlist_id = None;
                }
                self.profile_playlists.retain(|p| p.id != playlist_id);
                if self
                    .profile_selected_playlist
                    .as_ref()
                    .is_some_and(|p| p.id == playlist_id)
                {
                    self.profile_selected_playlist = None;
                }
                self.show_toast(
                    ctx,
                    ToastKind::Info,
                    playlist_deleted_toast(lang, &title),
                );
            }
            LibraryEvent::PlaylistTracksAdded {
                playlist_id,
                tracks,
                track_count,
            } => {
                let count = tracks.len();
                let mut pl_title = String::new();
                for pl in self
                    .playlists
                    .iter_mut()
                    .chain(self.profile_playlists.iter_mut())
                    .chain(self.profile_selected_playlist.iter_mut())
                {
                    if pl.id == playlist_id {
                        pl_title = pl.title.clone();
                        pl.track_count = track_count;
                        if pl.artwork_url.is_none() {
                            pl.artwork_url = tracks.first().and_then(|t| t.artwork_url.clone());
                        }
                        if !pl.tracks.is_empty() {
                            for t in &tracks {
                                if !pl.tracks.iter().any(|existing| existing.id == t.id) {
                                    pl.tracks.push(t.clone());
                                }
                            }
                        }
                    }
                }
                self.show_toast(
                    ctx,
                    ToastKind::Success,
                    added_to_playlist_toast(lang, &pl_title, count),
                );
            }
            LibraryEvent::PlaylistTrackRemoved {
                playlist_id,
                track_id,
                track_count,
            } => {
                let mut pl_title = String::new();
                for pl in self
                    .playlists
                    .iter_mut()
                    .chain(self.profile_playlists.iter_mut())
                    .chain(self.profile_selected_playlist.iter_mut())
                {
                    if pl.id == playlist_id {
                        pl_title = pl.title.clone();
                        pl.track_count = track_count;
                        pl.tracks.retain(|t| t.id != track_id);
                    }
                }
                self.show_toast(
                    ctx,
                    ToastKind::Info,
                    removed_from_playlist_toast(lang, &pl_title),
                );
            }
            LibraryEvent::PlaylistLikeChanged { playlist, liked } => {
                let title = playlist.title.clone();
                let pid = playlist.id;
                if liked {
                    if !self.playlists.iter().any(|p| p.id == pid) {
                        self.playlists.push(*playlist);
                    }
                } else {
                    self.playlists.retain(|p| p.id != pid);
                    if self.selected_playlist_id == Some(pid) {
                        self.selected_playlist_id = None;
                    }
                }
                self.show_toast(
                    ctx,
                    ToastKind::Success,
                    playlist_liked_toast(lang, &title, liked),
                );
            }
            LibraryEvent::OperationFailed {
                error,
                session_mode,
            } => {
                self.show_toast(
                    ctx,
                    ToastKind::Error,
                    playlist_op_failed_toast(lang, &error, session_mode),
                );
            }
        }
    }
}
