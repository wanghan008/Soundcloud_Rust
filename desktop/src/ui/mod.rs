pub mod backdrop;
#[cfg(feature = "demo-capture")]
pub mod demo;
pub mod icons;
pub mod login_view;
pub mod main_view;
pub mod now_playing;
pub mod player_bar;
pub mod profile_view;
pub mod settings_view;
pub mod sidebar;
pub mod theme;
pub mod titlebar;
pub mod widgets;
// [discover] SoundCloud signature experience (Radio, Home, Playlist search, Resolve, Waveform)
pub mod discover;
pub mod home_view;
pub mod waveform;
// [library]
pub mod history_view;
pub mod playlist_picker;
pub mod lyrics_view; // [audio]

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, Sender};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::api::discover::{pick_radio_tracks, DiscoverEvent, RADIO_FETCH_LIMIT}; // [ytm-search]
use crate::api::lyrics::fetch_lyrics_for_track; // [audio]
use crate::api::oauth_login::{
    import_firefox_oauth_token, run_browser_oauth_flow, OAuthLoginMode,
};
use crate::api::smart_radio::{
    effective_artist_key, filter_fresh_preserving_spacing, SmartRadioRequest,
}; // [ytm-search]
use crate::api::{SoundCloudClient, MOTLY_AUTH_API_HOST};
use crate::artwork::{ArtworkCache, ArtworkPalette};
use crate::audio::{
    list_output_devices, AudioEngine, EqParams, HeadlessController, MediaAction, MediaController,
    PlayTrackRequest,
};
use crate::config::{extract_smart_token, normalize_oauth_token, AppConfig, BackdropStyle};
use crate::i18n::{
    added_to_queue_toast, audio_output_toast, cleared_cache_toast, playback_failed_toast,
    signed_in_oauth_toast, signed_in_toast, tr, Language,
};
use crate::models::{
    AppEvent, LoginBrowserTab, NavTab, NowPlayingPane, Playlist, ProfileTab, RepeatMode,
    SearchMode, SearchSource, SettingsTab, StreamQuality, Toast, ToastKind, Track, User,
    UserProfile,
};
use crate::platform::{NativeApp, TrayAction, TrayController};
use crate::ui::backdrop::DynamicBackdrop;
use crate::ui::lyrics_view::LyricsViewState; // [audio]
use crate::ui::main_view::{render_main_view, MainViewProps};
use crate::ui::player_bar::{render_player_bar, PlayerBarProps};
use crate::ui::sidebar::{render_sidebar, SidebarProps};
use crate::ui::theme::{
    anim_bool, apply_theme, ease_out_cubic, lerp_color, resolve_accent, semibold, with_alpha,
    BG_BASE, ERROR_RED, GLASS_MODAL, GREEN_GO, TEXT_PRIMARY,
};
use crate::ui::titlebar::{handle_resize_edges, render_window_controls};
use crate::ui::widgets::{ambient_backdrop, soft_shadow};

const SEARCH_PAGE_SIZE: usize = 25;
const TOAST_LIFETIME_SECS: f64 = 4.0;

// [opt-05] Zero-clone frame helpers & lazy-sync guards.
#[inline]
fn select_playlist_ref(playlists: &[Playlist], selected_id: Option<u64>) -> Option<&Playlist> {
    selected_id.and_then(|id| playlists.iter().find(|p| p.id == id))
}

#[inline]
fn track_at(queue: &[Track], index: Option<usize>) -> Option<&Track> {
    index.and_then(|idx| queue.get(idx))
}

#[inline]
fn should_auto_sync_lyrics(now_playing_open: bool, np_pane: NowPlayingPane) -> bool {
    now_playing_open && np_pane == NowPlayingPane::Lyrics
}

#[inline]
fn headless_config_snapshot(cfg: &AppConfig) -> (bool, u64, bool, bool) {
    (
        cfg.prefer_hq,
        cfg.audio_cache_limit_mb,
        cfg.autoplay_radio,
        cfg.smart_radio,
    )
}

pub struct MotlyApp {
    rt: tokio::runtime::Handle,
    egui_ctx: egui::Context,
    cfg_path: PathBuf,
    cache_dir: PathBuf,
    cfg_path_display: String,
    cache_path_display: String,
    crash_log_display: String,
    config: AppConfig,
    client: SoundCloudClient,
    audio: AudioEngine,
    headless: HeadlessController,
    artwork: ArtworkCache,
    media: MediaController,
    tray: Option<TrayController>,
    backdrop: DynamicBackdrop,
    window_hidden: Arc<AtomicBool>,
    hide_requested: bool,
    frameless: bool,

    event_tx: Sender<AppEvent>,
    event_rx: Receiver<AppEvent>,
    media_rx: Receiver<MediaAction>,
    tray_rx: Receiver<TrayAction>,

    active_tab: NavTab,
    settings_tab: SettingsTab,
    login_browser_tab: LoginBrowserTab,
    show_token_plain: bool,
    now_playing_open: bool,
    user: Option<User>,
    token_input: String,
    auth_busy: bool,
    auth_error: Option<String>,
    oauth_waiting_url: Option<String>,
    oauth_waiting_host: Option<String>,
    oauth_cancel: Arc<AtomicBool>,
    oauth_flow_gen: u64,
    has_session_auth: bool,

    output_devices: Vec<String>,
    devices_busy: bool,
    cache_bytes: u64,
    cache_tracks: usize,

    search_query: String,
    search_mode: SearchMode,
    search_results: Vec<Track>,
    search_has_more: bool,
    search_users: Vec<UserProfile>,
    search_users_has_more: bool,
    search_busy: bool,
    search_error: Option<String>,
    search_gen: Arc<AtomicU64>, // [ytm-search]

    profile_view_open: bool,
    active_profile: Option<UserProfile>,
    profile_tab: ProfileTab,
    profile_popular: Vec<Track>,
    profile_tracks: Vec<Track>,
    profile_tracks_next: Option<String>,
    profile_playlists: Vec<Playlist>,
    profile_selected_playlist: Option<Playlist>,
    profile_likes: Vec<Track>,
    profile_likes_next: Option<String>,
    profile_busy: bool,
    profile_tracks_busy: bool,
    profile_likes_busy: bool,
    profile_follow_busy: bool,
    profile_error: Option<String>,

    likes_tracks: Vec<Track>,
    likes_filter: String,
    likes_next_href: Option<String>,
    likes_busy: bool,
    likes_error: Option<String>,

    playlists: Vec<Playlist>,
    selected_playlist_id: Option<u64>,
    pending_play_playlist_id: Option<u64>,
    playlists_busy: bool,
    playlists_error: Option<String>,

    queue: Vec<Track>,
    queue_index: Option<usize>,
    shuffle: bool,
    repeat: RepeatMode,
    current_quality: Option<StreamQuality>,
    active_load_gen: u64,
    is_buffering: bool,
    drag_seek_secs: Option<f64>,
    muted_restore: Option<f32>,
    last_media_playing: Option<bool>,

    // Backdrop & accent animation state
    accent_color: egui::Color32,
    dominant_tint: egui::Color32,
    bg_time: f64,
    last_frame_time: f64,

    toast: Option<Toast>,
    explicit_quit: bool,
    // [discover] Home / Radio / Playlist search / Resolve / Waveform state
    discover: discover::DiscoverState,
    // [library]
    library: crate::library::LibraryState,
    // [audio]
    np_pane: NowPlayingPane,
    lyrics_state: LyricsViewState,
    network_test_busy: bool,
    network_test_result: Option<String>,
}

impl MotlyApp {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        egui_ctx: &egui::Context,
        window: &Window,
        window_hidden: Arc<AtomicBool>,
        wake_tray: Arc<dyn Fn() + Send + Sync>,
        rt: tokio::runtime::Handle,
        cfg_path: PathBuf,
        cache_dir: PathBuf,
        crash_log_path: PathBuf,
        config: AppConfig,
    ) -> Self {
        apply_theme(egui_ctx);

        let (event_tx, event_rx) = crossbeam_channel::unbounded();
        let (media_tx, media_rx) = crossbeam_channel::unbounded();
        let (tray_tx, tray_rx) = crossbeam_channel::unbounded();

        let ctx_repaint = egui_ctx.clone();
        let hidden_for_wake = window_hidden.clone();
        let wake_ui: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            if !hidden_for_wake.load(Ordering::Acquire) {
                ctx_repaint.request_repaint();
            }
        });

        let hwnd_ptr: Option<*mut std::ffi::c_void> = window
            .window_handle()
            .ok()
            .and_then(|h| match h.as_raw() {
                RawWindowHandle::Win32(win) => Some(win.hwnd.get() as *mut std::ffi::c_void),
                _ => None,
            });
        let hwnd_isize: Option<isize> = hwnd_ptr.map(|p| p as isize);

        let eq_params = Arc::new(EqParams::default());
        eq_params.set(config.eq_enabled, &config.eq_gains, config.eq_no_clip);
        eq_params.dsp().apply_config(&config); // [audio]

        let client = SoundCloudClient::new_with_proxy(
            config.oauth_token.clone(),
            config.client_id.clone(),
            config.network_proxy_mode,
            &config.network_proxy_url,
        )
        .expect("HTTP client creation");
        if let Some(ref sid) = config.oauth_session_id {
            let host = config.oauth_api_host.clone();
            let sid_owned = sid.clone();
            rt.block_on(async {
                client.set_oauth_api_host(host).await;
                client.set_oauth_session_id(Some(sid_owned)).await;
            });
        }
        let audio = AudioEngine::new(
            rt.clone(),
            cache_dir.clone(),
            config.volume,
            config.playback_speed,
            config.output_device.clone(),
            eq_params,
            event_tx.clone(),
            window_hidden.clone(),
            wake_ui.clone(),
        );
        // Share SoundCloudClient's single reqwest::Client (avoids duplicate TLS cert stores in RAM).
        let artwork = ArtworkCache::new(rt.clone(), client.http_client(), window_hidden.clone());
        let media = MediaController::start(hwnd_ptr, media_tx, window_hidden.clone(), wake_ui.clone());
        let tray = TrayController::init(hwnd_isize, tray_tx, window_hidden.clone(), wake_tray);
        if let Some(ref t) = tray {
            t.set_language(config.language);
        }

        let headless = HeadlessController::spawn(
            rt.clone(),
            client.clone(),
            audio.clone(),
            media.clone(),
            event_tx.clone(),
            window_hidden.clone(),
            wake_ui,
        );
        audio.attach_headless_tx(headless.tx.clone());
        audio.set_next_provider(headless.next_provider()); // [audio]
        media.attach_headless_tx(headless.tx.clone());
        if let Some(ref t) = tray {
            t.attach_headless_tx(headless.tx.clone());
        }

        let cfg_path_display = cfg_path.display().to_string();
        let cache_path_display = cache_dir.display().to_string();
        let crash_log_display = crash_log_path.display().to_string();
        let (cache_bytes, cache_tracks) = audio.cache_stats();
        let has_session_auth = config
            .oauth_session_id
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let has_saved_token = config.oauth_token.is_some() || has_session_auth;
        let frameless = config.frameless_titlebar;
        let initial_accent = resolve_accent(config.accent_mode, None);

        let mut app = Self {
            rt,
            egui_ctx: egui_ctx.clone(),
            cfg_path,
            cache_dir,
            cfg_path_display,
            cache_path_display,
            crash_log_display,
            config,
            client,
            audio,
            headless,
            artwork,
            media,
            tray,
            backdrop: DynamicBackdrop::new(),
            window_hidden,
            hide_requested: false,
            frameless,
            event_tx,
            event_rx,
            media_rx,
            tray_rx,
            active_tab: if has_saved_token {
                NavTab::Likes
            } else {
                NavTab::Search
            },
            settings_tab: SettingsTab::Audio,
            login_browser_tab: LoginBrowserTab::default(),
            show_token_plain: false,
            now_playing_open: false,
            user: None,
            token_input: String::new(),
            auth_busy: false,
            auth_error: None,
            oauth_waiting_url: None,
            oauth_waiting_host: None,
            oauth_cancel: Arc::new(AtomicBool::new(false)),
            oauth_flow_gen: 0,
            has_session_auth,
            output_devices: Vec::new(),
            devices_busy: false,
            cache_bytes,
            cache_tracks,
            search_query: String::new(),
            search_mode: SearchMode::Tracks,
            search_results: Vec::new(),
            search_has_more: false,
            search_users: Vec::new(),
            search_users_has_more: false,
            search_busy: false,
            search_error: None,
            search_gen: Arc::new(AtomicU64::new(0)), // [ytm-search]
            profile_view_open: false,
            active_profile: None,
            profile_tab: ProfileTab::Popular,
            profile_popular: Vec::new(),
            profile_tracks: Vec::new(),
            profile_tracks_next: None,
            profile_playlists: Vec::new(),
            profile_selected_playlist: None,
            profile_likes: Vec::new(),
            profile_likes_next: None,
            profile_busy: false,
            profile_tracks_busy: false,
            profile_likes_busy: false,
            profile_follow_busy: false,
            profile_error: None,
            likes_tracks: Vec::new(),
            likes_filter: String::new(),
            likes_next_href: None,
            likes_busy: false,
            likes_error: None,
            playlists: Vec::new(),
            selected_playlist_id: None,
            pending_play_playlist_id: None,
            playlists_busy: false,
            playlists_error: None,
            queue: Vec::new(),
            queue_index: None,
            shuffle: false,
            repeat: RepeatMode::Off,
            current_quality: None,
            active_load_gen: 0,
            is_buffering: false,
            drag_seek_secs: None,
            muted_restore: None,
            last_media_playing: None,
            accent_color: initial_accent,
            dominant_tint: initial_accent,
            bg_time: 0.0,
            last_frame_time: 0.0,
            toast: None,
            explicit_quit: false,
            discover: discover::DiscoverState::default(), // [discover]
            // [library]
            library: crate::library::LibraryState::default(),
            // [audio]
            np_pane: NowPlayingPane::default(),
            lyrics_state: LyricsViewState::default(),
            network_test_busy: false,
            network_test_result: None,
        };

        // [library] Restore session (paused at saved position), history and offline manifest.
        app.init_library();
        app.discover_init(); // [smart-radio]

        if has_saved_token {
            app.trigger_verify_auth();
        }

        #[cfg_attr(not(feature = "demo-capture"), allow(unused_mut))]
        let mut demo_loaded = false;
        #[cfg(feature = "demo-capture")]
        if let Some(d) = demo::build_demo(egui_ctx, &mut app.artwork) {
            demo_loaded = true;
            app.frameless = true;
            app.user = Some(d.user);
            app.likes_tracks = d.tracks.clone();
            app.playlists = d.playlists;
            if let Some(prof) = d.profile {
                app.profile_view_open = true;
                app.active_profile = Some(prof);
                app.profile_popular = app.likes_tracks.clone();
                app.profile_tracks = app.likes_tracks.clone();
                app.profile_playlists = app.playlists.clone();
            }
            app.queue = d.tracks;
            app.queue_index = Some(0);
            app.active_tab = d.active_tab;
            app.settings_tab = d.settings_tab;
            app.now_playing_open = d.now_playing_open;
            app.current_quality = Some(d.quality);
            app.config.eq_enabled = d.eq_enabled;
            app.config.eq_gains = d.eq_gains;
            app.output_devices = d.output_devices;
            app.cache_bytes = d.cache_bytes;
            app.cache_tracks = d.cache_tracks;
            app.drag_seek_secs = Some(108.0);
            app.accent_color = egui::Color32::from_rgb(255, 96, 36);
            if let Some(pal) = app.artwork.palette_for(app.queue[0].artwork_url.as_deref()) {
                app.backdrop.snap_to(pal);
                app.dominant_tint = pal.dominant;
            }
        }

        if !demo_loaded {
            app.refresh_output_devices_async();
        }

        app
    }

    fn wake_ui_closure(&self) -> Arc<dyn Fn() + Send + Sync> {
        let ctx = self.egui_ctx.clone();
        let hidden = self.window_hidden.clone();
        Arc::new(move || {
            if !hidden.load(Ordering::Acquire) {
                ctx.request_repaint();
            }
        })
    }

    fn sync_headless(&self) {
        self.headless.sync_from_ui(
            &self.queue,
            self.queue_index,
            self.repeat,
            self.config.prefer_hq,
            self.config.audio_cache_limit_mb,
            self.active_load_gen,
            self.is_buffering,
        );
        self.headless.set_autoplay_radio(self.config.autoplay_radio); // [discover]
        self.discover_sync_headless(); // [smart-radio]
    }

    fn show_toast(&mut self, ctx: &egui::Context, kind: ToastKind, msg: impl Into<String>) {
        self.toast = Some(Toast {
            message: msg.into(),
            kind,
            created_at: ctx.input(|i| i.time),
        });
    }

    fn save_config(&self) {
        self.config.save_to_background(self.cfg_path.clone());
    }

    fn current_track(&self) -> Option<&Track> {
        track_at(&self.queue, self.queue_index)
    }

    // [opt-05] Runs blocking WASAPI / ALSA output device enumeration off the UI thread.
    fn refresh_output_devices_async(&mut self) {
        if self.devices_busy {
            return;
        }
        self.devices_busy = true;
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn_blocking(move || {
            let devices = list_output_devices();
            let _ = tx.send(AppEvent::OutputDevicesLoaded(devices));
            wake();
        });
    }

    fn seek_to(&mut self, secs: f64, is_playing: bool) {
        let has_track = self.audio.snapshot().has_track;
        if has_track {
            self.audio.seek_async(self.client.clone(), secs);
        }
        self.media.set_playback(is_playing, secs.max(0.0));
        // [library]
        self.on_library_seek(secs, has_track);
    }

    fn trigger_verify_auth(&mut self) {
        if self.auth_busy {
            return;
        }
        self.auth_busy = true;
        self.auth_error = None;
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.verify_token_and_fetch_me().await {
                Ok(user) => {
                    let cid = client.current_client_id().await;
                    let _ = tx.send(AppEvent::AuthVerified {
                        user,
                        client_id: cid,
                    });
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::AuthFailed(e));
                }
            }
            wake();
        });
    }

    fn start_browser_oauth(&mut self, ctx: &egui::Context, mode: OAuthLoginMode) {
        self.oauth_cancel.store(true, Ordering::Release);
        let cancel = Arc::new(AtomicBool::new(false));
        self.oauth_cancel = cancel.clone();
        self.oauth_flow_gen += 1;
        let flow_gen = self.oauth_flow_gen;

        self.auth_busy = true;
        self.auth_error = None;
        self.oauth_waiting_url = None;
        self.oauth_waiting_host = None;

        let http = self.client.http_client();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            run_browser_oauth_flow(http, mode, cancel, flow_gen, tx, wake).await;
        });
        let s = tr(self.config.language);
        let msg = match mode {
            OAuthLoginMode::PrimaryWithFallback => s.toast_opening_browser,
            OAuthLoginMode::FallbackOnly => s.toast_opening_backup_browser,
        };
        self.show_toast(ctx, ToastKind::Info, msg);
    }

    fn cancel_browser_oauth(&mut self, ctx: &egui::Context) {
        self.oauth_cancel.store(true, Ordering::Release);
        self.oauth_flow_gen += 1;
        self.auth_busy = false;
        self.oauth_waiting_url = None;
        self.oauth_waiting_host = None;
        let msg = tr(self.config.language).toast_oauth_cancelled;
        self.show_toast(ctx, ToastKind::Info, msg);
    }

    // [opt-05] Scans Firefox/Zen/LibreWolf cookies on `spawn_blocking` so copying/reading
    // multi-megabyte SQLite files never stalls the UI frame loop.
    fn import_browser_cookie(&mut self) {
        if self.auth_busy {
            return;
        }
        self.auth_busy = true;
        self.auth_error = None;
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn_blocking(move || {
            let res = import_firefox_oauth_token();
            let _ = tx.send(AppEvent::BrowserCookieImported(res));
            wake();
        });
    }

    fn sign_in_with_token(&mut self, raw: &str) {
        let s = tr(self.config.language);
        let Some(token) = extract_smart_token(raw).or_else(|| normalize_oauth_token(raw)) else {
            self.auth_error = Some(s.err_invalid_token.to_string());
            return;
        };
        self.oauth_cancel.store(true, Ordering::Release);
        self.oauth_waiting_url = None;
        self.oauth_waiting_host = None;
        self.config.oauth_token = Some(token.clone());
        self.config.oauth_session_id = None;
        self.config.oauth_api_host = None;
        self.has_session_auth = false;
        self.save_config();
        let client = self.client.clone();
        self.rt.block_on(async {
            client.set_oauth_session_id(None).await;
            client.set_oauth_api_host(None).await;
            client.set_oauth_token(Some(token)).await;
        });
        self.token_input.clear();
        self.trigger_verify_auth();
    }

    fn logout(&mut self, ctx: &egui::Context) {
        self.oauth_cancel.store(true, Ordering::Release);
        self.oauth_flow_gen += 1;
        self.oauth_waiting_url = None;
        self.oauth_waiting_host = None;
        self.auth_busy = false;
        self.user = None;
        self.show_token_plain = false;
        let prev_sid = self.config.oauth_session_id.take();
        let prev_host = self.config.oauth_api_host.take();
        self.config.oauth_token = None;
        self.has_session_auth = false;
        self.save_config();
        self.likes_tracks.clear();
        self.likes_next_href = None;
        self.playlists.clear();
        self.selected_playlist_id = None;
        self.pending_play_playlist_id = None;
        self.auth_error = None;
        let client = self.client.clone();
        self.rt.block_on(async {
            client.set_oauth_token(None).await;
            client.set_oauth_session_id(None).await;
            client.set_oauth_api_host(None).await;
        });
        if let Some(sid) = prev_sid {
            let http = self.client.http_client();
            self.rt.spawn(async move {
                SoundCloudClient::logout_remote_session(http, sid, prev_host).await;
            });
        }
        let msg = tr(self.config.language).toast_signed_out;
        self.show_toast(ctx, ToastKind::Info, msg);
    }

    fn ytm_hl(&self) -> &'static str {
        match self.config.language {
            Language::Vietnamese => "vi",
            Language::English => "en",
        }
    }

    fn trigger_search(&mut self, query: String, append: bool) {
        let trimmed = query.trim().to_string();
        if trimmed.is_empty() || (append && self.search_busy) {
            return;
        }
        // [discover] Pasted soundcloud.com links are resolved and opened/played directly.
        if self.discover_intercept_search(&trimmed, append) {
            return;
        }
        self.active_tab = NavTab::Search;
        self.profile_view_open = false;
        self.now_playing_open = false;
        self.search_busy = true;
        self.search_error = None;
        let mode = self.search_mode;
        let source = self.config.search_source;
        let hl = self.ytm_hl();
        let my_gen = if append {
            self.search_gen.load(Ordering::Acquire)
        } else {
            self.search_gen.fetch_add(1, Ordering::AcqRel) + 1
        };
        let gen_guard = Arc::clone(&self.search_gen);
        let offset = match mode {
            SearchMode::Tracks => {
                if append {
                    self.search_results.len()
                } else {
                    0
                }
            }
            SearchMode::Users => {
                if append {
                    self.search_users.len()
                } else {
                    0
                }
            }
            // [discover]
            SearchMode::Playlists => {
                if append {
                    self.discover.search_playlists_offset
                } else {
                    0
                }
            }
        };
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match mode {
                SearchMode::Tracks => {
                    let res = match source {
                        SearchSource::YtMusic => {
                            client
                                .search_ytm_official_tracks(
                                    &trimmed,
                                    crate::api::ytmusic::DEFAULT_YTM_RESOLVE_LIMIT,
                                    offset,
                                    hl,
                                )
                                .await
                        }
                        SearchSource::SoundCloud => {
                            client.search_tracks(&trimmed, SEARCH_PAGE_SIZE, offset).await
                        }
                    };
                    if gen_guard.load(Ordering::Acquire) != my_gen {
                        return;
                    }
                    match res {
                        Ok((tracks, has_more)) => {
                            let _ = tx.send(AppEvent::SearchResults {
                                tracks,
                                has_more,
                                append,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(AppEvent::SearchFailed(e));
                        }
                    }
                }
                SearchMode::Users => {
                    let res = client.search_users(&trimmed, SEARCH_PAGE_SIZE, offset).await;
                    if gen_guard.load(Ordering::Acquire) != my_gen {
                        return;
                    }
                    match res {
                        Ok((users, has_more)) => {
                            let _ = tx.send(AppEvent::UserSearchResults {
                                users,
                                has_more,
                                append,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(AppEvent::UserSearchFailed(e));
                        }
                    }
                }
                // [discover] + [ytm-search]
                SearchMode::Playlists => match source {
                    SearchSource::YtMusic => {
                        let res = client
                            .search_ytm_official_playlists(&trimmed, offset, hl)
                            .await;
                        if gen_guard.load(Ordering::Acquire) != my_gen {
                            return;
                        }
                        let ev = match res {
                            Ok((playlists, has_more)) => DiscoverEvent::PlaylistSearchResults {
                                playlists,
                                has_more,
                                append,
                            },
                            Err(e) => DiscoverEvent::PlaylistSearchFailed(e),
                        };
                        let _ = tx.send(AppEvent::Discover(ev));
                    }
                    SearchSource::SoundCloud => {
                        if gen_guard.load(Ordering::Acquire) == my_gen {
                            discover::run_playlist_search(&client, &trimmed, offset, append, &tx)
                                .await;
                        }
                    }
                },
            }
            wake();
        });
    }

    /// [ytm-search] Resolves tracks for a synthetic YouTube Music playlist/album card.
    fn spawn_ytm_playlist_tracks(&self, playlist_id: u64) {
        let client = self.client.clone();
        let hl = self.ytm_hl();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            let ev = match client.fetch_ytm_playlist_tracks_by_id(playlist_id, hl).await {
                Ok(tracks) => DiscoverEvent::PlaylistTracksLoaded {
                    playlist_id,
                    tracks,
                },
                Err(error) => DiscoverEvent::PlaylistTracksFailed { playlist_id, error },
            };
            let _ = tx.send(AppEvent::Discover(ev));
            wake();
        });
    }

    /// [ytm-search] Immediately prefills Up Next with 12+ diverse related songs when the user
    /// clicks a single track row in Search Results, without interrupting track #0 playback.
    fn prefill_single_track_radio(&mut self, seed_track: Track) {
        let seed_id = seed_track.id;
        let use_smart = self.config.smart_radio;
        let smart_req = use_smart.then(|| {
            SmartRadioRequest::from_app_state(
                Some(&seed_track),
                &self.queue,
                &self.library.history,
                &self.likes_tracks,
                &self.discover.charts,
                &self.discover.taste,
                crate::library::unix_now(),
            )
        });
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            let mut raw_tracks = Vec::new();
            if let Some(ref req) = smart_req {
                if let Ok(list) = client.fetch_smart_radio_tracks(req).await {
                    raw_tracks = list;
                }
            }
            if raw_tracks.is_empty() {
                if let Ok(list) = client.fetch_related_tracks(seed_id, RADIO_FETCH_LIMIT).await {
                    raw_tracks = list;
                }
            }
            // Strip covers/remixes of the exact same seed song so Up Next stays genuinely diverse!
            let diverse: Vec<Track> = raw_tracks
                .into_iter()
                .filter(|cand| !crate::api::ytmusic::is_same_song_variant(&seed_track, cand))
                .collect();
            if !diverse.is_empty() {
                let _ = tx.send(AppEvent::SearchRadioPrefilled {
                    seed_id,
                    tracks: diverse,
                });
                wake();
            }
        });
    }

    fn open_profile(&mut self, user_id: u64, force_refresh: bool) {
        if user_id == 0 {
            return;
        }
        self.now_playing_open = false;
        self.profile_view_open = true;
        self.profile_selected_playlist = None;
        if !force_refresh && self.active_profile.as_ref().is_some_and(|p| p.id == user_id) {
            return;
        }
        let switching = self.active_profile.as_ref().is_none_or(|p| p.id != user_id);
        if switching {
            self.active_profile = None;
            self.profile_tab = ProfileTab::Popular;
            self.profile_popular.clear();
            self.profile_tracks.clear();
            self.profile_tracks_next = None;
            self.profile_playlists.clear();
            self.profile_likes.clear();
            self.profile_likes_next = None;
        }
        self.profile_busy = true;
        self.profile_tracks_busy = false;
        self.profile_likes_busy = false;
        self.profile_error = None;

        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            let (prof_res, top_res, tracks_res, pls_res) = tokio::join!(
                client.fetch_user_profile(user_id),
                client.fetch_user_top_tracks(user_id),
                client.fetch_user_tracks(user_id, None),
                client.fetch_user_playlists(user_id),
            );
            match prof_res {
                Ok(profile) => {
                    let popular = top_res.unwrap_or_default();
                    let (tracks, tracks_next) = tracks_res.unwrap_or_default();
                    let playlists = pls_res.unwrap_or_default();
                    let _ = tx.send(AppEvent::ProfileLoaded {
                        user_id,
                        profile: Box::new(profile),
                        popular,
                        tracks,
                        tracks_next,
                        playlists,
                    });
                }
                Err(error) => {
                    let _ = tx.send(AppEvent::ProfileFailed { user_id, error });
                }
            }
            wake();
        });
    }

    fn load_more_profile_tracks(&mut self) {
        let Some(uid) = self.active_profile.as_ref().map(|p| p.id) else {
            return;
        };
        if self.profile_tracks_busy {
            return;
        }
        let Some(next) = self.profile_tracks_next.clone() else {
            return;
        };
        self.profile_tracks_busy = true;
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            if let Ok((tracks, next_href)) = client.fetch_user_tracks(uid, Some(&next)).await {
                let _ = tx.send(AppEvent::ProfileTracksPage {
                    user_id: uid,
                    tracks,
                    next_href,
                });
            }
            wake();
        });
    }

    fn load_profile_likes(&mut self, append: bool) {
        let Some(uid) = self.active_profile.as_ref().map(|p| p.id) else {
            return;
        };
        if self.profile_likes_busy {
            return;
        }
        let next = if append {
            let Some(n) = self.profile_likes_next.clone() else {
                return;
            };
            Some(n)
        } else {
            None
        };
        self.profile_likes_busy = true;
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.fetch_user_likes(uid, next.as_deref()).await {
                Ok((tracks, next_href)) => {
                    let _ = tx.send(AppEvent::ProfileLikesPage {
                        user_id: uid,
                        tracks,
                        next_href,
                    });
                }
                Err(_) => {
                    let _ = tx.send(AppEvent::ProfileLikesPage {
                        user_id: uid,
                        tracks: Vec::new(),
                        next_href: None,
                    });
                }
            }
            wake();
        });
    }

    fn toggle_follow_profile(&mut self, ctx: &egui::Context, target_id: u64, follow: bool) {
        let Some(my_id) = self.user.as_ref().map(|u| u.id) else {
            self.profile_view_open = false;
            self.active_tab = NavTab::Settings;
            self.settings_tab = SettingsTab::Account;
            let msg = tr(self.config.language).toast_signin_to_follow;
            self.show_toast(ctx, ToastKind::Info, msg);
            return;
        };
        if self.profile_follow_busy {
            return;
        }
        self.profile_follow_busy = true;
        if let Some(ref mut prof) = self.active_profile {
            if prof.id == target_id {
                prof.is_following = follow;
                if follow {
                    prof.followers_count = prof.followers_count.saturating_add(1);
                } else {
                    prof.followers_count = prof.followers_count.saturating_sub(1);
                }
            }
        }
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            let res = client.set_user_followed(my_id, target_id, follow).await;
            let _ = tx.send(AppEvent::FollowToggleResult {
                user_id: target_id,
                is_following: follow,
                error: res.err(),
            });
            wake();
        });
    }

    fn trigger_likes(&mut self, append: bool) {
        let Some(uid) = self.user.as_ref().map(|u| u.id) else {
            return;
        };
        if self.likes_busy {
            return;
        }
        let next = if append {
            self.likes_next_href.clone()
        } else {
            None
        };
        if append && next.is_none() {
            return;
        }
        self.likes_busy = true;
        self.likes_error = None;
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.fetch_likes(uid, next.as_deref()).await {
                Ok((tracks, next_href)) => {
                    let _ = tx.send(AppEvent::LikesLoaded {
                        tracks,
                        next_href,
                        append,
                    });
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::LikesFailed(e));
                }
            }
            wake();
        });
    }

    fn trigger_playlists(&mut self) {
        let Some(uid) = self.user.as_ref().map(|u| u.id) else {
            return;
        };
        if self.playlists_busy {
            return;
        }
        self.playlists_busy = true;
        self.playlists_error = None;
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.fetch_playlists(uid).await {
                Ok(pls) => {
                    let _ = tx.send(AppEvent::PlaylistsLoaded(pls));
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::PlaylistsFailed(e));
                }
            }
            wake();
        });
    }

    fn trigger_playlist_tracks(&mut self, playlist_id: u64, open_view: bool) {
        if open_view {
            self.active_tab = NavTab::Playlists;
            self.now_playing_open = false;
            self.selected_playlist_id = Some(playlist_id);
        }
        self.playlists_busy = true;
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.fetch_playlist_tracks(playlist_id).await {
                Ok(tracks) => {
                    let _ = tx.send(AppEvent::PlaylistTracksLoaded {
                        playlist_id,
                        tracks,
                    });
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::PlaylistTracksFailed(e));
                }
            }
            wake();
        });
    }

    fn shuffle_queue_in_place(&mut self) -> bool {
        if self.queue.len() <= 1 {
            return false;
        }
        let mut seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
        if seed == 0 {
            seed = 0xDEAD_BEEF_CAFE_BABE;
        }
        let mut next_u64 = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };

        if let Some(cur) = self.queue_index {
            if cur < self.queue.len() {
                self.queue.swap(0, cur);
                self.queue_index = Some(0);
                let tail = &mut self.queue[1..];
                for i in (1..tail.len()).rev() {
                    let j = (next_u64() as usize) % (i + 1);
                    tail.swap(i, j);
                }
                return true;
            }
        }
        for i in (1..self.queue.len()).rev() {
            let j = (next_u64() as usize) % (i + 1);
            self.queue.swap(i, j);
        }
        true
    }

    fn shuffle_upcoming_queue(&mut self) {
        if self.shuffle_queue_in_place() {
            self.sync_headless();
        }
    }

    fn play_queue_at(&mut self, index: usize) {
        let Some(track) = self.queue.get(index).cloned() else {
            return;
        };
        self.discover_before_play_index(index); // [smart-radio]
        self.queue_index = Some(index);
        self.is_buffering = true;
        self.current_quality = None;
        self.drag_seek_secs = None;
        self.last_media_playing = Some(true);

        self.media
            .set_metadata(&track.title, &track.artist, track.duration_ms as f64 / 1000.0);
        self.media.set_playback(true, 0.0);

        self.active_load_gen = self.audio.play_track(
            self.client.clone(),
            PlayTrackRequest {
                track_id: track.id,
                duration_hint_ms: track.duration_ms,
                prefer_hq: self.config.prefer_hq,
                cache_limit_mb: self.config.audio_cache_limit_mb,
            },
        );
        self.sync_headless();
        // [library]
        self.on_library_play_started(&track);
    }

    fn play_next(&mut self, from_ended: bool) {
        if self.queue.is_empty() {
            return;
        }
        if from_ended && self.repeat == RepeatMode::One {
            if let Some(cur) = self.queue_index {
                self.play_queue_at(cur);
                return;
            }
        }
        let next_idx = match self.queue_index {
            Some(i) if i + 1 < self.queue.len() => Some(i + 1),
            _ if !from_ended || self.repeat == RepeatMode::All => Some(0),
            _ => None,
        };
        if let Some(idx) = next_idx {
            self.play_queue_at(idx);
        }
        // [discover] Autoplay Radio when the queue ended (Repeat Off).
        if next_idx.is_none() && from_ended {
            self.discover_start_radio();
        }
    }

    fn play_prev(&mut self) {
        if self.queue.is_empty() {
            return;
        }
        let snap = self.audio.snapshot();
        if snap.position_secs > 3.0 {
            self.seek_to(0.0, snap.is_playing);
            return;
        }
        let prev_idx = match self.queue_index {
            Some(i) if i > 0 => i - 1,
            _ => self.queue.len() - 1,
        };
        self.play_queue_at(prev_idx);
    }

    fn toggle_play_or_start(&mut self) {
        let snap = self.audio.snapshot();
        if snap.has_track {
            let now_playing = self.audio.toggle_pause();
            self.media.set_playback(now_playing, snap.position_secs);
            self.last_media_playing = Some(now_playing);
        } else if !self.queue.is_empty() {
            // [library] Resume at saved session offset on first play, else start at 0.0s.
            self.start_or_resume_queue();
        }
    }

    fn toggle_like(&mut self, ctx: &egui::Context, track_id: u64, now_liked: bool) {
        let Some(uid) = self.user.as_ref().map(|u| u.id) else {
            self.active_tab = NavTab::Settings;
            self.settings_tab = SettingsTab::Account;
            self.now_playing_open = false;
            let msg = tr(self.config.language).toast_signin_to_like;
            self.show_toast(ctx, ToastKind::Info, msg);
            return;
        };
        self.apply_like_state(track_id, now_liked);

        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            if let Err(e) = client.set_track_liked(uid, track_id, now_liked).await {
                let _ = tx.send(AppEvent::LikeToggleFailed {
                    track_id,
                    revert_to: !now_liked,
                    error: e,
                });
                wake();
            }
        });
    }

    fn apply_like_state(&mut self, track_id: u64, liked: bool) {
        for list in [
            &mut self.search_results,
            &mut self.likes_tracks,
            &mut self.queue,
            &mut self.profile_popular,
            &mut self.profile_tracks,
            &mut self.profile_likes,
        ] {
            for t in list.iter_mut() {
                if t.id == track_id {
                    t.liked = liked;
                }
            }
        }
        for pl in self
            .playlists
            .iter_mut()
            .chain(self.profile_playlists.iter_mut())
            .chain(self.profile_selected_playlist.iter_mut())
        {
            for t in &mut pl.tracks {
                if t.id == track_id {
                    t.liked = liked;
                }
            }
        }
        self.discover_apply_like_state(track_id, liked); // [discover]
        // [library]
        self.on_library_like_changed(track_id, liked);
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        if let Some(synced) = self.headless.take_ui_sync() {
            self.queue_index = synced.queue_index;
            self.active_load_gen = synced.active_load_gen;
            self.is_buffering = synced.is_buffering;
            self.queue.extend(synced.radio_appended); // [discover] tray Autoplay Radio
        }

        while let Ok(ev) = self.event_rx.try_recv() {
            match ev {
                AppEvent::AuthVerified { user, client_id } => {
                    self.auth_busy = false;
                    self.auth_error = None;
                    if let Some(cid) = client_id {
                        if self.config.client_id.as_deref() != Some(cid.as_str()) {
                            self.config.client_id = Some(cid);
                            self.save_config();
                        }
                    }
                    let welcome = signed_in_toast(self.config.language, &user.username);
                    self.user = Some(user);
                    self.show_toast(ctx, ToastKind::Success, welcome);
                    self.trigger_likes(false);
                    self.trigger_playlists();
                }
                AppEvent::AuthFailed(err) => {
                    self.auth_busy = false;
                    self.oauth_waiting_url = None;
                    self.oauth_waiting_host = None;
                    self.auth_error = Some(err.clone());
                    self.show_toast(ctx, ToastKind::Error, err);
                }
                AppEvent::OAuthLoginUrlReady {
                    auth_url,
                    api_host,
                    flow_gen,
                } => {
                    if flow_gen == self.oauth_flow_gen {
                        self.oauth_waiting_url = Some(auth_url);
                        self.oauth_waiting_host = Some(api_host);
                    }
                }
                AppEvent::OAuthSessionCompleted {
                    session_id,
                    api_host,
                    user,
                    flow_gen,
                } => {
                    if flow_gen == self.oauth_flow_gen {
                        self.auth_busy = false;
                        self.oauth_waiting_url = None;
                        self.oauth_waiting_host = None;
                        self.auth_error = None;
                        self.has_session_auth = true;
                        self.config.oauth_token = None;
                        self.config.oauth_session_id = Some(session_id.clone());
                        self.config.oauth_api_host = Some(api_host.clone());
                        self.save_config();
                        let client = self.client.clone();
                        let host_owned = api_host.clone();
                        self.rt.block_on(async {
                            client.set_oauth_token(None).await;
                            client.set_oauth_api_host(Some(host_owned)).await;
                            client.set_oauth_session_id(Some(session_id)).await;
                        });
                        let welcome = signed_in_oauth_toast(
                            self.config.language,
                            &user.username,
                            api_host == MOTLY_AUTH_API_HOST,
                        );
                        self.user = Some(user);
                        self.show_toast(ctx, ToastKind::Success, welcome);
                        self.trigger_likes(false);
                        self.trigger_playlists();
                    }
                }
                AppEvent::SearchResults {
                    mut tracks,
                    has_more,
                    append,
                } => {
                    self.search_busy = false;
                    self.search_has_more = has_more;
                    if !self.likes_tracks.is_empty() {
                        let liked_ids: HashSet<u64> =
                            self.likes_tracks.iter().map(|t| t.id).collect();
                        for t in &mut tracks {
                            if liked_ids.contains(&t.id) {
                                t.liked = true;
                            }
                        }
                    }
                    if append {
                        self.search_results.extend(tracks);
                    } else {
                        self.search_results = tracks;
                    }
                }
                AppEvent::SearchFailed(err) => {
                    self.search_busy = false;
                    self.search_error = Some(err.clone());
                    self.show_toast(ctx, ToastKind::Error, err);
                }
                AppEvent::UserSearchResults {
                    users,
                    has_more,
                    append,
                } => {
                    self.search_busy = false;
                    self.search_users_has_more = has_more;
                    if append {
                        self.search_users.extend(users);
                    } else {
                        self.search_users = users;
                    }
                }
                AppEvent::UserSearchFailed(err) => {
                    self.search_busy = false;
                    self.search_error = Some(err.clone());
                    self.show_toast(ctx, ToastKind::Error, err);
                }
                AppEvent::ProfileLoaded {
                    user_id,
                    profile,
                    popular,
                    tracks,
                    tracks_next,
                    playlists,
                } => {
                    let matches = self
                        .active_profile
                        .as_ref()
                        .is_none_or(|p| p.id == user_id)
                        || self.profile_busy;
                    if matches {
                        self.profile_busy = false;
                        self.profile_error = None;
                        self.active_profile = Some(*profile);
                        self.profile_popular = popular;
                        self.profile_tracks = tracks;
                        self.profile_tracks_next = tracks_next;
                        self.profile_playlists = playlists;
                    }
                }
                AppEvent::ProfileFailed { user_id, error } => {
                    if self.active_profile.as_ref().is_none_or(|p| p.id == user_id) {
                        self.profile_busy = false;
                        self.profile_error = Some(error.clone());
                        self.show_toast(ctx, ToastKind::Error, error);
                    }
                }
                AppEvent::ProfileTracksPage {
                    user_id,
                    tracks,
                    next_href,
                } => {
                    if self.active_profile.as_ref().is_some_and(|p| p.id == user_id) {
                        self.profile_tracks_busy = false;
                        self.profile_tracks.extend(tracks);
                        self.profile_tracks_next = next_href;
                    }
                }
                AppEvent::ProfileLikesPage {
                    user_id,
                    tracks,
                    next_href,
                } => {
                    if self.active_profile.as_ref().is_some_and(|p| p.id == user_id) {
                        self.profile_likes_busy = false;
                        if next_href.is_some() || !tracks.is_empty() {
                            self.profile_likes.extend(tracks);
                        }
                        self.profile_likes_next = next_href;
                    }
                }
                AppEvent::FollowToggleResult {
                    user_id,
                    is_following,
                    error,
                } => {
                    self.profile_follow_busy = false;
                    if let Some(err) = error {
                        if let Some(ref mut prof) = self.active_profile {
                            if prof.id == user_id {
                                prof.is_following = !is_following;
                                if !is_following {
                                    prof.followers_count = prof.followers_count.saturating_add(1);
                                } else {
                                    prof.followers_count = prof.followers_count.saturating_sub(1);
                                }
                            }
                        }
                        self.show_toast(ctx, ToastKind::Error, err);
                    }
                }
                AppEvent::LikesLoaded {
                    tracks,
                    next_href,
                    append,
                } => {
                    self.likes_busy = false;
                    self.likes_next_href = next_href;
                    if append {
                        self.likes_tracks.extend(tracks);
                    } else {
                        self.likes_tracks = tracks;
                    }
                }
                AppEvent::LikesFailed(err) => {
                    self.likes_busy = false;
                    self.likes_error = Some(err.clone());
                    self.show_toast(ctx, ToastKind::Error, err);
                }
                AppEvent::PlaylistsLoaded(pls) => {
                    self.playlists_busy = false;
                    self.playlists = pls;
                }
                AppEvent::PlaylistsFailed(err) => {
                    self.playlists_busy = false;
                    self.playlists_error = Some(err.clone());
                    self.show_toast(ctx, ToastKind::Error, err);
                }
                AppEvent::PlaylistTracksLoaded {
                    playlist_id,
                    tracks,
                } => {
                    self.playlists_busy = false;
                    self.profile_busy = false;
                    for pl in self
                        .playlists
                        .iter_mut()
                        .chain(self.profile_playlists.iter_mut())
                        .chain(self.profile_selected_playlist.iter_mut())
                    {
                        if pl.id == playlist_id {
                            pl.tracks = tracks.clone();
                        }
                    }
                    if self.pending_play_playlist_id == Some(playlist_id) {
                        self.pending_play_playlist_id = None;
                        if !tracks.is_empty() {
                            self.queue = tracks;
                            self.play_queue_at(0);
                        }
                    }
                }
                AppEvent::PlaylistTracksFailed(err) => {
                    self.playlists_busy = false;
                    self.pending_play_playlist_id = None;
                    self.playlists_error = Some(err.clone());
                    self.show_toast(ctx, ToastKind::Error, err);
                }
                AppEvent::LikeToggleFailed {
                    track_id,
                    revert_to,
                    error,
                } => {
                    self.apply_like_state(track_id, revert_to);
                    self.show_toast(ctx, ToastKind::Error, error);
                }
                AppEvent::TrackBuffering {
                    generation,
                    buffering,
                } => {
                    if generation >= self.active_load_gen {
                        self.active_load_gen = generation;
                        self.is_buffering = buffering;
                    }
                }
                AppEvent::TrackLoadReady {
                    generation,
                    quality,
                } => {
                    if generation == self.active_load_gen {
                        let entered_preview =
                            quality.is_preview() && self.current_quality != Some(StreamQuality::Preview);
                        self.is_buffering = false;
                        self.current_quality = Some(quality);
                        let (b, c) = self.audio.cache_stats();
                        self.cache_bytes = b;
                        self.cache_tracks = c;
                        if entered_preview {
                            if let Some(track) = track_at(&self.queue, self.queue_index) {
                                let dur = self.audio.snapshot().duration_secs;
                                self.media.set_metadata(&track.title, &track.artist, dur);
                            }
                            self.show_toast(
                                ctx,
                                ToastKind::Info,
                                tr(self.config.language).preview_toast,
                            );
                        }
                    }
                }
                AppEvent::TrackLoadFailed { generation, error } => {
                    if generation == self.active_load_gen {
                        self.is_buffering = false;
                        let msg = playback_failed_toast(self.config.language, &error);
                        self.show_toast(ctx, ToastKind::Error, msg);
                    }
                }
                AppEvent::ProxyTestResult(result) => {
                    self.network_test_busy = false;
                    self.network_test_result = Some(result.clone());
                    let kind = if result.starts_with("连接成功") { ToastKind::Success } else { ToastKind::Error };
                    self.show_toast(ctx, kind, result);
                }
                AppEvent::AudioEnded => {
                    self.discover_on_audio_ended(); // [smart-radio]
                    self.play_next(true);
                }
                AppEvent::Discover(ev) => {
                    if let DiscoverEvent::PlaylistTracksLoaded {
                        playlist_id,
                        ref tracks,
                    } = ev
                    {
                        if crate::api::ytmusic::is_ytm_playlist_id(playlist_id) {
                            if let Some(pl) = self
                                .discover
                                .open_playlist
                                .as_mut()
                                .filter(|p| p.id == playlist_id)
                            {
                                pl.track_count = tracks.len();
                            }
                            for pl in &mut self.discover.search_playlists {
                                if pl.id == playlist_id {
                                    pl.tracks = tracks.clone();
                                    pl.track_count = tracks.len();
                                }
                            }
                        }
                    }
                    self.discover_handle_event(ctx, ev); // [discover]
                }
                // [library]
                AppEvent::Library(lib_ev) => {
                    self.handle_library_event(ctx, lib_ev);
                }
                // [audio]
                AppEvent::LyricsLoaded { track_id, payload } => {
                    if self.current_track().map(|t| t.id) == Some(track_id) {
                        self.lyrics_state = LyricsViewState::Loaded { track_id, payload };
                    }
                }
                AppEvent::LyricsFailed { track_id, error } => {
                    if self.current_track().map(|t| t.id) == Some(track_id) {
                        self.lyrics_state = LyricsViewState::Failed { track_id, error };
                    }
                }
                // [opt-05]
                AppEvent::OutputDevicesLoaded(devices) => {
                    self.devices_busy = false;
                    self.output_devices = devices;
                }
                AppEvent::BrowserCookieImported(res) => {
                    if self.user.is_none() && self.oauth_waiting_url.is_none() {
                        self.auth_busy = false;
                        let s = tr(self.config.language);
                        match res {
                            Ok(tok) => {
                                self.sign_in_with_token(&tok);
                                self.show_toast(ctx, ToastKind::Info, s.toast_cookie_imported);
                            }
                            Err(err) if err.is_empty() => {
                                self.show_toast(ctx, ToastKind::Info, s.toast_cookie_not_found);
                            }
                            Err(err) => {
                                self.auth_error = Some(err.clone());
                                self.show_toast(ctx, ToastKind::Error, err);
                            }
                        }
                    }
                }
                // [ytm-search] Append diverse Up Next radio tracks behind single-clicked search track
                AppEvent::SearchRadioPrefilled { seed_id, tracks } => {
                    if self.current_track().map(|t| t.id) == Some(seed_id) {
                        let existing: HashSet<u64> = self.queue.iter().map(|t| t.id).collect();
                        let picked = if self.config.smart_radio {
                            let prev_artist = self.current_track().and_then(effective_artist_key);
                            filter_fresh_preserving_spacing(tracks, &existing, prev_artist)
                        } else {
                            pick_radio_tracks(tracks, &existing)
                        };
                        if !picked.is_empty() {
                            let already_ended = !self.is_buffering
                                && !self.audio.snapshot().is_playing
                                && self.queue_index.is_some_and(|i| i + 1 >= self.queue.len());
                            let start = self.queue.len();
                            self.queue.extend(picked);
                            if already_ended {
                                self.play_queue_at(start);
                            } else {
                                self.sync_headless();
                            }
                        }
                    }
                }
            }
        }

        while let Ok(action) = self.media_rx.try_recv() {
            match action {
                MediaAction::Play => self.audio.play(),
                MediaAction::Pause => self.audio.pause(),
                MediaAction::Toggle => self.toggle_play_or_start(),
                MediaAction::Next => self.play_next(false),
                MediaAction::Previous => self.play_prev(),
                MediaAction::SeekTo(secs) => {
                    let playing = self.audio.snapshot().is_playing;
                    self.seek_to(secs, playing);
                }
                MediaAction::SeekRelative(delta) => {
                    let snap = self.audio.snapshot();
                    self.seek_to((snap.position_secs + delta).max(0.0), snap.is_playing);
                }
            }
        }

        while let Ok(action) = self.tray_rx.try_recv() {
            match action {
                TrayAction::HideRequested => {
                    if self.tray.is_some() {
                        self.hide_requested = true;
                    }
                }
                TrayAction::ShowRequested => {
                    if let Some(ref tray) = self.tray {
                        tray.mark_shown();
                    }
                }
                TrayAction::PlayPause => self.toggle_play_or_start(),
                TrayAction::Next => self.play_next(false),
                TrayAction::Previous => self.play_prev(),
                TrayAction::Quit => {
                    // [library]
                    self.save_library_session_on_exit();
                    self.explicit_quit = true;
                    self.audio.stop();
                }
            }
        }
    }

    fn paint_backdrop(
        &mut self,
        ctx: &egui::Context,
        now: f64,
        is_playing: bool,
        now_playing_t: f32,
    ) -> bool {
        let dt = (now - self.last_frame_time).clamp(0.0, 0.1);
        self.last_frame_time = now;

        let animated = self.config.backdrop_style == BackdropStyle::Kawarp && is_playing;
        if animated {
            self.bg_time += dt;
        }

        let palette = {
            let current_art_url =
                track_at(&self.queue, self.queue_index).and_then(|t| t.artwork_url.as_deref());
            self.artwork
                .palette_for(current_art_url)
                .unwrap_or_else(ArtworkPalette::idle)
        };

        let screen = ctx.content_rect();
        let bg_painter = ctx.layer_painter(egui::LayerId::background());
        let brightness = self.config.bg_brightness;

        match self.config.backdrop_style {
            BackdropStyle::Kawarp | BackdropStyle::StaticCover => {
                let is_anim = self.config.backdrop_style == BackdropStyle::Kawarp && is_playing;
                self.backdrop.paint(
                    ctx,
                    &bg_painter,
                    screen,
                    palette,
                    self.bg_time,
                    dt,
                    now,
                    is_anim,
                    brightness,
                    now_playing_t,
                )
            }
            BackdropStyle::AmbientGlow => {
                ambient_backdrop(&bg_painter, screen, self.accent_color, brightness);
                false
            }
            BackdropStyle::SolidDark => {
                bg_painter.rect_filled(screen, 0.0, BG_BASE);
                false
            }
        }
    }

    fn render_toast(&mut self, ctx: &egui::Context, now: f64) -> bool {
        let Some(ref toast) = self.toast else {
            return false;
        };
        let age = now - toast.created_at;
        if age >= TOAST_LIFETIME_SECS {
            self.toast = None;
            return false;
        }
        let fade_in = (age / 0.16).clamp(0.0, 1.0) as f32;
        let fade_out = ((TOAST_LIFETIME_SECS - age) / 0.32).clamp(0.0, 1.0) as f32;
        let alpha = fade_in.min(fade_out);

        let dot_col = match toast.kind {
            ToastKind::Info => self.accent_color,
            ToastKind::Success => GREEN_GO,
            ToastKind::Error => ERROR_RED,
        };

        let screen = ctx.content_rect();
        let over = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("motly_toast"),
        ));
        let max_w = (screen.width() * 0.45).clamp(200.0, 420.0);
        let mut job = egui::text::LayoutJob::single_section(
            toast.message.clone(),
            egui::text::TextFormat::simple(semibold(12.5), with_alpha(TEXT_PRIMARY, alpha)),
        );
        job.wrap.max_width = max_w - 34.0;
        let galley = ctx.fonts_mut(|f| f.layout_job(job));
        let box_size = galley.size() + egui::vec2(34.0, 18.0);
        let rect = egui::Rect::from_min_size(
            egui::pos2(
                screen.right() - box_size.x - 18.0,
                screen.bottom() - 104.0 - box_size.y,
            ),
            box_size,
        );

        soft_shadow(&over, rect, 12.0, 18.0, 0.45 * alpha);
        over.rect_filled(
            rect,
            egui::CornerRadius::same(12),
            with_alpha(GLASS_MODAL, 0.94 * alpha),
        );
        over.rect_stroke(
            rect,
            egui::CornerRadius::same(12),
            egui::Stroke::new(1.0_f32, with_alpha(dot_col, 0.44 * alpha)),
            egui::StrokeKind::Inside,
        );
        over.circle_filled(
            egui::pos2(rect.left() + 14.0, rect.center().y),
            3.8,
            with_alpha(dot_col, alpha),
        );
        over.galley(
            egui::pos2(rect.left() + 24.0, rect.top() + 9.0),
            galley,
            with_alpha(TEXT_PRIMARY, alpha),
        );

        true
    }

    // [audio] Fetches synced/plain LRCLib lyrics strictly for the currently playing track.
    fn sync_lyrics_for_active_track(&mut self, force: bool) {
        let Some(track) = self.current_track() else {
            self.lyrics_state = LyricsViewState::Idle;
            return;
        };
        if !force && self.lyrics_state.track_id() == Some(track.id) {
            return;
        }
        let track_id = track.id;
        let title = track.title.clone();
        let artist = track.artist.clone();
        let duration_ms = track.duration_ms;
        self.lyrics_state = LyricsViewState::Loading { track_id };
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match fetch_lyrics_for_track(&title, &artist, duration_ms).await {
                Ok(payload) => {
                    let _ = tx.send(AppEvent::LyricsLoaded { track_id, payload });
                }
                Err(error) => {
                    let _ = tx.send(AppEvent::LyricsFailed { track_id, error });
                }
            }
            wake();
        });
    }
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod opt05_tests {
    use super::*;
    use crate::config::AccentMode;

    fn sample_track(id: u64) -> Track {
        Track {
            id,
            urn: format!("soundcloud:tracks:{id}"),
            title: format!("Track {id}"),
            artist: "Artist".to_string(),
            artist_id: Some(10),
            artist_urn: None,
            artist_avatar_url: None,
            duration_ms: 180_000,
            artwork_url: Some(format!("https://img.example/{id}.jpg")),
            permalink_url: None,
            track_authorization: None,
            is_go_plus: false,
            liked: false,
        }
    }

    #[test]
    fn select_playlist_and_track_borrow_in_place_without_cloning() {
        let playlists = vec![
            Playlist {
                id: 11,
                title: "Set A".to_string(),
                creator: "DJ".to_string(),
                creator_id: Some(1),
                is_album: false,
                artwork_url: None,
                track_count: 1,
                tracks: vec![sample_track(101)],
            },
            Playlist {
                id: 22,
                title: "Set B".to_string(),
                creator: "DJ".to_string(),
                creator_id: Some(1),
                is_album: true,
                artwork_url: None,
                track_count: 2,
                tracks: vec![sample_track(201), sample_track(202)],
            },
        ];

        assert!(select_playlist_ref(&playlists, None).is_none());
        assert!(select_playlist_ref(&playlists, Some(99)).is_none());
        let borrowed = select_playlist_ref(&playlists, Some(22)).expect("playlist 22");
        assert!(std::ptr::eq(borrowed, &playlists[1]));

        let queue = vec![sample_track(1), sample_track(2)];
        assert!(track_at(&queue, None).is_none());
        assert!(track_at(&queue, Some(5)).is_none());
        let cur = track_at(&queue, Some(1)).expect("track at 1");
        assert!(std::ptr::eq(cur, &queue[1]));
    }

    #[test]
    fn lazy_lyrics_guard_requires_open_now_playing_and_lyrics_pane() {
        assert!(!should_auto_sync_lyrics(false, NowPlayingPane::UpNext));
        assert!(!should_auto_sync_lyrics(false, NowPlayingPane::Lyrics));
        assert!(!should_auto_sync_lyrics(true, NowPlayingPane::UpNext));
        assert!(should_auto_sync_lyrics(true, NowPlayingPane::Lyrics));
    }

    #[test]
    fn headless_config_snapshot_ignores_appearance_and_eq_changes() {
        let base = AppConfig::default();
        let snap0 = headless_config_snapshot(&base);

        let mut ui_only = base.clone();
        ui_only.bg_brightness = 0.65;
        ui_only.backdrop_style = BackdropStyle::SolidDark;
        ui_only.accent_mode = AccentMode::Violet;
        ui_only.compact_rows = !base.compact_rows;
        ui_only.eq_enabled = true;
        ui_only.eq_gains[0] = 6.0;
        ui_only.playback_speed = 1.25;
        ui_only.crossfade_secs = 4.0;
        assert_eq!(headless_config_snapshot(&ui_only), snap0);

        let mut hq_changed = base.clone();
        hq_changed.prefer_hq = !base.prefer_hq;
        assert_ne!(headless_config_snapshot(&hq_changed), snap0);

        let mut cache_changed = base.clone();
        cache_changed.audio_cache_limit_mb = base.audio_cache_limit_mb + 100;
        assert_ne!(headless_config_snapshot(&cache_changed), snap0);

        let mut radio_changed = base.clone();
        radio_changed.autoplay_radio = !base.autoplay_radio;
        assert_ne!(headless_config_snapshot(&radio_changed), snap0);

        let mut smart_changed = base;
        smart_changed.smart_radio = !smart_changed.smart_radio;
        assert_ne!(headless_config_snapshot(&smart_changed), snap0);
    }
}

impl NativeApp for MotlyApp {
    fn take_hide_request(&mut self) -> bool {
        std::mem::take(&mut self.hide_requested)
    }

    fn should_close_to_tray(&self) -> bool {
        self.config.close_to_tray && self.tray.is_some()
    }

    fn explicit_quit_requested(&self) -> bool {
        self.explicit_quit || self.tray.as_ref().is_some_and(|t| t.quit_requested())
    }

    fn on_hide_to_tray(&mut self, ctx: &egui::Context, _window: &Window) {
        // [library]
        self.on_library_hide();
        self.sync_headless();
        self.artwork.release_gpu_textures();
        self.backdrop.release_texture();
        icons::clear_icon_cache(ctx);
        if let Some(ref tray) = self.tray {
            tray.hide_now();
        }
    }

    fn on_restore_from_tray(&mut self) {
        if let Some(ref tray) = self.tray {
            tray.mark_shown();
        }
        // [library]
        self.on_library_restore();
    }

    fn on_exit(&mut self) {
        // [library]
        self.save_library_session_on_exit();
        self.audio.stop();
    }

    fn update(&mut self, ctx: &egui::Context, _window: &Window) {
        if self.window_hidden.load(Ordering::Acquire) {
            return;
        }

        let now = ctx.input(|i| i.time);
        self.drain_events(ctx);
        if self.hide_requested || self.explicit_quit_requested() {
            return;
        }
        self.artwork.drain_ready(ctx);

        #[cfg_attr(not(feature = "demo-capture"), allow(unused_mut))]
        let mut snap = self.audio.snapshot();
        #[cfg(feature = "demo-capture")]
        if std::env::var_os("MOTLY_DEMO_VIEW").is_some() && !snap.has_track {
            snap.has_track = true;
            snap.is_playing = true;
            snap.position_secs = 108.0;
            snap.duration_secs = 222.0;
        }
        // [library]
        self.prepare_library_frame(&mut snap);

        if snap.has_track && self.last_media_playing != Some(snap.is_playing) {
            self.last_media_playing = Some(snap.is_playing);
            self.media.set_playback(snap.is_playing, snap.position_secs);
        }
        if let Some(ref tray) = self.tray {
            let meta = track_at(&self.queue, self.queue_index)
                .map(|t| (t.title.as_str(), t.artist.as_str()));
            tray.update_now_playing(meta, snap.is_playing);
        }

        // [opt-05] Lazy lyrics network guard: drop stale lyrics when track changes and only
        // auto-query LRCLib when Now Playing is open on the Lyrics pane.
        let active_track_id = track_at(&self.queue, self.queue_index).map(|t| t.id);
        if self.lyrics_state.track_id() != active_track_id {
            self.lyrics_state = LyricsViewState::Idle;
        }
        if should_auto_sync_lyrics(self.now_playing_open, self.np_pane) {
            self.sync_lyrics_for_active_track(false); // [audio]
        }
        let sleep_status = self.audio.sleep_status(); // [audio]

        // Smooth converging cover-art accent & glass tint
        let (accent_shifting, target_dom) = {
            let art_url =
                track_at(&self.queue, self.queue_index).and_then(|t| t.artwork_url.as_deref());
            self.artwork.sync_active_hero(art_url); // [audio]
            let extracted = self.artwork.accent_for(art_url);
            let target_accent = resolve_accent(self.config.accent_mode, extracted);
            let shifting = self.accent_color != target_accent;
            if shifting {
                self.accent_color = lerp_color(self.accent_color, target_accent, 0.14);
            }
            let dom = self
                .artwork
                .palette_for(art_url)
                .map(|p| p.dominant)
                .unwrap_or(self.accent_color);
            (shifting, dom)
        };
        if self.dominant_tint != target_dom {
            self.dominant_tint = lerp_color(self.dominant_tint, target_dom, 0.14);
        }

        // Global keyboard shortcuts when no text input holds focus
        if !ctx.wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.now_playing_open {
                self.now_playing_open = false;
            } else if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
                self.toggle_play_or_start();
            } else if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::ArrowRight)) {
                self.play_next(false);
            } else if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::ArrowLeft)) {
                self.play_prev();
            }
        }

        // Frameless 8-way resize edges
        handle_resize_edges(ctx, self.frameless);

        // Animated slide-up Now Playing sheet progress (0.0 -> 1.0 over 260ms)
        let now_playing_t = ease_out_cubic(anim_bool(
            ctx,
            egui::Id::new("motly_np_sheet"),
            self.now_playing_open,
            0.26,
        ));
        let sheet_animating = now_playing_t > 0.01 && now_playing_t < 0.99;

        // ── 1. Moving Cover-Color Backdrop (64×48 CPU plasma, zero GLSL bloat) ─
        let crossfading = self.paint_backdrop(ctx, now, snap.is_playing, now_playing_t);

        // ── 2. Floating Pill Liquid Glass Player Dock (Bottom) ───────────────
        let eq_or_speed = self.audio.eq_active()
            || (self.config.playback_speed - 1.0).abs() > 0.01
            || self.config.normalize_volume
            || self.config.crossfade_secs >= 0.05;
        let bar_action = render_player_bar(
            ctx,
            PlayerBarProps {
                artwork: &mut self.artwork,
                current_track: track_at(&self.queue, self.queue_index),
                snap: &snap,
                quality: self.current_quality,
                buffering: self.is_buffering,
                shuffle: self.shuffle,
                repeat: self.repeat,
                eq_or_speed_active: eq_or_speed,
                now_playing_open: self.now_playing_open,
                queue_open: !self.now_playing_open && self.active_tab == NavTab::Queue,
                drag_seek: &mut self.drag_seek_secs,
                volume: &mut self.config.volume,
                muted_restore: &mut self.muted_restore,
                accent: self.accent_color,
                dominant_tint: self.dominant_tint,
                time: now,
                lang: self.config.language,
                // [audio]
                sleep_status,
            },
        );

        if bar_action.toggle_play {
            self.toggle_play_or_start();
        }
        if bar_action.next {
            self.play_next(false);
        }
        if bar_action.prev {
            self.play_prev();
        }
        if bar_action.toggle_shuffle {
            self.shuffle = !self.shuffle;
            if self.shuffle {
                self.shuffle_upcoming_queue();
                let msg = tr(self.config.language).toast_queue_shuffled;
                self.show_toast(ctx, ToastKind::Info, msg);
            }
        }
        if bar_action.cycle_repeat {
            self.repeat = self.repeat.next();
            self.sync_headless();
            let lbl = self.repeat.label(self.config.language);
            self.show_toast(ctx, ToastKind::Info, lbl);
        }
        if let Some(secs) = bar_action.seek_secs {
            self.seek_to(secs, snap.is_playing);
        }
        if let Some(vol) = bar_action.volume_changed {
            self.audio.set_volume(vol);
        }
        if bar_action.volume_committed.is_some() {
            self.save_config();
        }
        if let Some((tid, liked)) = bar_action.toggle_like {
            self.toggle_like(ctx, tid, liked);
        }
        if bar_action.toggle_now_playing {
            self.now_playing_open = !self.now_playing_open;
            if should_auto_sync_lyrics(self.now_playing_open, self.np_pane) {
                self.sync_lyrics_for_active_track(false);
            }
        }
        if bar_action.open_queue {
            self.now_playing_open = false;
            self.active_tab = NavTab::Queue;
        }
        if bar_action.open_audio_settings {
            self.now_playing_open = false;
            self.profile_view_open = false;
            self.profile_selected_playlist = None;
            self.active_tab = NavTab::Settings;
            self.settings_tab = SettingsTab::Equalizer;
        }
        if let Some(aid) = bar_action.open_artist {
            self.open_profile(aid, false);
        }
        if let Some(mode) = bar_action.set_sleep_timer {
            self.audio.set_sleep_timer(mode); // [audio]
        }

        // ── 3. Floating Rounded Liquid Glass Sidebar ─────────────────────────
        let sidebar_hidden = now_playing_t >= 0.98;
        if !sidebar_hidden {
            let side_action = render_sidebar(
                ctx,
                SidebarProps {
                    active_tab: &mut self.active_tab,
                    now_playing_open: self.now_playing_open,
                    collapsed: &mut self.config.sidebar_collapsed,
                    artwork: &mut self.artwork,
                    playlists: &self.playlists,
                    selected_playlist_id: self.selected_playlist_id,
                    likes_count: self.likes_tracks.len(),
                    queue_count: self.queue.len(),
                    accent: self.accent_color,
                    dominant_tint: self.dominant_tint,
                    opacity_mul: 1.0 - now_playing_t,
                    frameless: self.frameless,
                    lang: self.config.language,
                },
            );
            if let Some(tab) = side_action.tab_clicked {
                self.now_playing_open = false;
                self.profile_view_open = false;
                self.profile_selected_playlist = None;
                self.selected_playlist_id = None;
                if tab == NavTab::Settings {
                    self.refresh_output_devices_async();
                    let (b, c) = self.audio.cache_stats();
                    self.cache_bytes = b;
                    self.cache_tracks = c;
                }
            }
            if let Some(pid) = side_action.open_playlist {
                self.profile_view_open = false;
                self.profile_selected_playlist = None;
                self.trigger_playlist_tracks(pid, true);
            }
            if side_action.collapsed_changed {
                self.save_config();
            }
        }

        // ── 4. Floating Rounded Liquid Glass Main Stage / Now Playing ────────
        self.discover_pre_frame(&snap); // [discover] waveform playback mirror + lazy fetch
        let prev_headless_cfg = headless_config_snapshot(&self.config);
        let selected_pl: Option<&Playlist> =
            select_playlist_ref(&self.playlists, self.selected_playlist_id);

        let main_action = render_main_view(
            ctx,
            MainViewProps {
                active_tab: self.active_tab,
                settings_tab: &mut self.settings_tab,
                browser_tab: &mut self.login_browser_tab,
                show_token: &mut self.show_token_plain,
                now_playing_open: self.now_playing_open,
                config: &mut self.config,
                artwork: &mut self.artwork,
                user: self.user.as_ref(),
                token_input: &mut self.token_input,
                auth_busy: self.auth_busy,
                auth_error: self.auth_error.as_deref(),
                oauth_waiting_url: self.oauth_waiting_url.as_deref(),
                oauth_waiting_host: self.oauth_waiting_host.as_deref(),
                has_session_auth: self.has_session_auth,
                output_devices: &self.output_devices,
                cache_bytes: self.cache_bytes,
                cache_tracks: self.cache_tracks,
                cfg_path: &self.cfg_path_display,
                cache_path: &self.cache_path_display,
                crash_log_path: &self.crash_log_display,
                current_track: track_at(&self.queue, self.queue_index),
                current_quality: self.current_quality,
                is_playing: snap.is_playing,
                search_query: &mut self.search_query,
                search_mode: &mut self.search_mode,
                search_results: &self.search_results,
                search_has_more: self.search_has_more,
                search_users: &self.search_users,
                search_users_has_more: self.search_users_has_more,
                search_busy: self.search_busy,
                search_error: self.search_error.as_deref(),
                profile_view_open: self.profile_view_open,
                active_profile: self.active_profile.as_ref(),
                profile_tab: &mut self.profile_tab,
                profile_popular: &self.profile_popular,
                profile_tracks: &self.profile_tracks,
                profile_tracks_has_more: self.profile_tracks_next.is_some(),
                profile_tracks_busy: self.profile_tracks_busy,
                profile_playlists: &self.profile_playlists,
                profile_selected_playlist: self.profile_selected_playlist.as_ref(),
                profile_likes: &self.profile_likes,
                profile_likes_has_more: self.profile_likes_next.is_some(),
                profile_likes_busy: self.profile_likes_busy,
                profile_busy: self.profile_busy,
                profile_follow_busy: self.profile_follow_busy,
                profile_error: self.profile_error.as_deref(),
                likes_tracks: &self.likes_tracks,
                likes_filter: &mut self.likes_filter,
                likes_has_more: self.likes_next_href.is_some(),
                likes_busy: self.likes_busy,
                likes_error: self.likes_error.as_deref(),
                playlists: &self.playlists,
                selected_playlist: selected_pl,
                playlists_busy: self.playlists_busy,
                playlists_error: self.playlists_error.as_deref(),
                queue: &self.queue,
                queue_index: self.queue_index,
                accent: self.accent_color,
                dominant_tint: self.dominant_tint,
                now_playing_t,
                sidebar_hidden,
                time: now,
                frameless: self.frameless,
                discover: &mut self.discover, // [discover]
                // [library]
                library: &mut self.library,
                // [audio]
                np_pane: &mut self.np_pane,
                lyrics: &self.lyrics_state,
                position_secs: self.drag_seek_secs.unwrap_or(snap.position_secs),
                sleep_status,
                network_test_busy: self.network_test_busy,
                network_test_result: self.network_test_result.as_deref(),
            },
        );

        // Handle main view actions
        let mut discover_act = main_action.discover;
        // [ytm-search] Intercept YT Music synthetic playlists before SoundCloud `/playlists/{id}`
        if discover_act
            .open_playlist
            .as_ref()
            .is_some_and(|pl| crate::api::ytmusic::is_ytm_playlist_id(pl.id))
        {
            if let Some(pl) = discover_act.open_playlist.take() {
                let pid = pl.id;
                let needs_tracks = pl.tracks.is_empty();
                self.active_tab = NavTab::Search;
                self.profile_view_open = false;
                self.now_playing_open = false;
                self.discover.open_playlist = Some(pl);
                self.discover.open_playlist_busy = needs_tracks;
                if needs_tracks {
                    self.spawn_ytm_playlist_tracks(pid);
                }
            }
        }
        if discover_act
            .play_playlist
            .as_ref()
            .is_some_and(|pl| crate::api::ytmusic::is_ytm_playlist_id(pl.id))
        {
            if let Some(pl) = discover_act.play_playlist.take() {
                if !pl.tracks.is_empty() {
                    self.queue = pl.tracks;
                    self.play_queue_at(0);
                } else {
                    self.discover.pending_play_playlist = Some(pl.id);
                    self.spawn_ytm_playlist_tracks(pl.id);
                }
            }
        }

        if let Some(q) = main_action.submit_search {
            self.trigger_search(q, false);
        }
        // [discover] Home / Playlists search / waveform seek intents (+ lazy Home loading)
        self.discover_handle_action(discover_act);
        if main_action.search_source_changed {
            self.save_config();
            self.discover.open_playlist = None;
            self.discover.open_playlist_busy = false;
            self.search_results.clear();
            self.search_has_more = false;
            self.discover.search_playlists.clear();
            self.discover.search_playlists_has_more = false;
            self.discover.search_playlists_offset = 0;
            let q = self.search_query.trim().to_string();
            if !q.is_empty() && self.search_mode != SearchMode::Users {
                self.trigger_search(q, false);
            }
        }
        if main_action.search_mode_changed {
            let q = self.search_query.trim().to_string();
            let empty_target = match self.search_mode {
                SearchMode::Tracks => self.search_results.is_empty(),
                SearchMode::Users => self.search_users.is_empty(),
                SearchMode::Playlists => self.discover.search_playlists.is_empty(), // [discover]
            };
            if !q.is_empty() && empty_target {
                self.trigger_search(q, false);
            }
        }
        if main_action.load_more_search {
            let q = self.search_query.clone();
            self.trigger_search(q, true);
        }
        // [ytm-search] Single-track search click: play ONLY that 1 song + prefill Smart Radio Up Next!
        if let Some(track) = main_action.play_single_search_track {
            let seed = track.clone();
            self.shuffle = false;
            self.queue = vec![track];
            self.play_queue_at(0);
            if self.config.autoplay_radio {
                self.prefill_single_track_radio(seed);
            }
        }
        if let Some((idx, list)) = main_action
            .play_track_in_list
            .or(main_action.profile.play_track_in_list)
        {
            self.queue = list;
            self.play_queue_at(idx);
        }
        if let Some(list) = main_action
            .play_shuffled_list
            .or(main_action.profile.play_shuffled_list)
        {
            if !list.is_empty() {
                self.queue = list;
                self.queue_index = None;
                self.shuffle = true;
                self.shuffle_queue_in_place();
                self.play_queue_at(0);
            }
        }
        if let Some(idx) = main_action.play_queue_index.or(main_action.now_playing.play_queue_index)
        {
            self.play_queue_at(idx);
        }
        if let Some(idx) = main_action
            .remove_queue_index
            .or(main_action.now_playing.remove_queue_index)
        {
            if idx < self.queue.len() {
                self.queue.remove(idx);
                if let Some(cur) = self.queue_index {
                    if idx == cur {
                        self.audio.stop();
                        self.queue_index = None;
                    } else if idx < cur {
                        self.queue_index = Some(cur - 1);
                    }
                }
                self.sync_headless();
            }
        }
        if main_action.shuffle_queue || main_action.now_playing.shuffle_queue {
            self.shuffle = true;
            self.shuffle_upcoming_queue();
            let msg = tr(self.config.language).toast_queue_shuffled;
            self.show_toast(ctx, ToastKind::Info, msg);
        }
        if main_action.clear_queue || main_action.now_playing.clear_queue {
            self.audio.stop();
            self.queue.clear();
            self.queue_index = None;
            self.current_quality = None;
            self.now_playing_open = false;
            self.sync_headless();
        }
        if let Some(track) = main_action.enqueue_track.or(main_action.profile.enqueue_track) {
            let title = track.title.clone();
            self.queue.push(track);
            self.sync_headless();
            let msg = added_to_queue_toast(self.config.language, &title);
            self.show_toast(ctx, ToastKind::Info, msg);
        }
        if let Some((tid, liked)) = main_action
            .toggle_like
            .or(main_action.now_playing.toggle_like)
            .or(main_action.profile.toggle_like)
        {
            self.toggle_like(ctx, tid, liked);
        }
        if main_action.load_more_likes {
            self.trigger_likes(true);
        }
        if main_action.refresh_likes {
            self.trigger_likes(false);
        }
        if let Some(pid) = main_action.open_playlist {
            self.trigger_playlist_tracks(pid, true);
        }
        if let Some(pid) = main_action.play_playlist {
            let loaded = self
                .playlists
                .iter()
                .find(|p| p.id == pid)
                .map(|p| p.tracks.clone())
                .unwrap_or_default();
            if !loaded.is_empty() {
                self.queue = loaded;
                self.play_queue_at(0);
            } else {
                self.pending_play_playlist_id = Some(pid);
                self.trigger_playlist_tracks(pid, false);
            }
        }
        if main_action.close_playlist {
            self.selected_playlist_id = None;
        }
        if main_action.refresh_playlists {
            self.trigger_playlists();
        }
        if main_action.open_account_settings {
            self.now_playing_open = false;
            self.profile_view_open = false;
            self.active_tab = NavTab::Settings;
            self.settings_tab = SettingsTab::Account;
        }
        if main_action.start_browser_oauth {
            self.now_playing_open = false;
            self.profile_view_open = false;
            self.active_tab = NavTab::Settings;
            self.settings_tab = SettingsTab::Account;
            self.login_browser_tab = LoginBrowserTab::ChromiumAndAll;
            self.start_browser_oauth(ctx, OAuthLoginMode::PrimaryWithFallback);
        }
        if let Some(aid) = main_action
            .open_artist
            .or(main_action.now_playing.open_artist)
            .or(main_action.profile.open_artist)
        {
            self.open_profile(aid, false);
        }
        if main_action.profile.back {
            self.profile_view_open = false;
            self.profile_selected_playlist = None;
        }
        if main_action.profile.refresh {
            if let Some(uid) = self.active_profile.as_ref().map(|p| p.id) {
                self.open_profile(uid, true);
            }
        }
        if let Some((uid, follow)) = main_action.profile.toggle_follow {
            self.toggle_follow_profile(ctx, uid, follow);
        }
        if main_action.profile.switch_to_likes {
            self.load_profile_likes(false);
        }
        if main_action.profile.load_more_tracks {
            self.load_more_profile_tracks();
        }
        if main_action.profile.load_more_likes {
            self.load_profile_likes(true);
        }
        if let Some(pl) = main_action.profile.open_playlist {
            let pid = pl.id;
            let need_fetch = pl.tracks.is_empty();
            self.profile_selected_playlist = Some(pl);
            if need_fetch {
                self.trigger_playlist_tracks(pid, false);
            }
        }
        if let Some(pl) = main_action.profile.play_playlist {
            if !pl.tracks.is_empty() {
                self.queue = pl.tracks;
                self.play_queue_at(0);
            } else {
                let pid = pl.id;
                self.pending_play_playlist_id = Some(pid);
                self.trigger_playlist_tracks(pid, false);
            }
        }
        if main_action.profile.close_playlist {
            self.profile_selected_playlist = None;
        }
        if let Some(url) = main_action.profile.open_external {
            let _ = webbrowser::open(&url);
        }
        if main_action.now_playing.close {
            self.now_playing_open = false;
        }
        if let Some(url) = main_action.now_playing.copy_link {
            ctx.copy_text(url);
            let msg = tr(self.config.language).toast_track_link_copied;
            self.show_toast(ctx, ToastKind::Success, msg);
        }
        // [audio]
        if let Some(secs) = main_action.now_playing.seek_secs {
            self.seek_to(secs, snap.is_playing);
        }
        if main_action.now_playing.retry_lyrics {
            self.sync_lyrics_for_active_track(true);
        } else if should_auto_sync_lyrics(self.now_playing_open, self.np_pane) {
            self.sync_lyrics_for_active_track(false);
        }
        if let Some(mode) = main_action.now_playing.set_sleep_timer {
            self.audio.set_sleep_timer(mode);
        }

        // Handle Settings actions
        let st = main_action.settings;
        if st.eq_changed {
            self.audio.set_eq(
                self.config.eq_enabled,
                &self.config.eq_gains,
                self.config.eq_no_clip,
            );
        }
        if st.dsp_changed {
            self.audio.apply_dsp_config(&self.config); // [audio]
        }
        if let Some(mode) = st.set_sleep_timer {
            self.audio.set_sleep_timer(mode); // [audio]
        }
        if let Some(spd) = st.speed_changed {
            self.audio.set_speed(spd);
        }
        if let Some(dev) = st.output_device_changed {
            let label = dev
                .as_deref()
                .unwrap_or(tr(self.config.language).system_default)
                .to_string();
            self.audio.set_output_device(dev);
            let msg = audio_output_toast(self.config.language, &label);
            self.show_toast(ctx, ToastKind::Info, msg);
        }
        if st.refresh_devices {
            self.refresh_output_devices_async();
        }
        if st.clear_cache {
            match self.audio.clear_cache() {
                Ok(n) => {
                    let (b, c) = self.audio.cache_stats();
                    self.cache_bytes = b;
                    self.cache_tracks = c;
                    let msg = cleared_cache_toast(self.config.language, n);
                    self.show_toast(ctx, ToastKind::Success, msg);
                }
                Err(e) => self.show_toast(ctx, ToastKind::Error, e),
            }
        }
        if st.refresh_cache_stats {
            let (b, c) = self.audio.cache_stats();
            self.cache_bytes = b;
            self.cache_tracks = c;
        }
        if st.start_browser_oauth {
            self.start_browser_oauth(ctx, OAuthLoginMode::PrimaryWithFallback);
        }
        if st.start_browser_oauth_fallback {
            self.start_browser_oauth(ctx, OAuthLoginMode::FallbackOnly);
        }
        if st.cancel_browser_oauth {
            self.cancel_browser_oauth(ctx);
        }
        if st.import_browser_cookie {
            self.import_browser_cookie();
        }
        if let Some(url) = st.open_external_url {
            let _ = webbrowser::open(&url);
        }
        if let Some(text) = st.copy_text {
            ctx.copy_text(text);
            let msg = tr(self.config.language).toast_link_copied;
            self.show_toast(ctx, ToastKind::Success, msg);
        }
        if let Some(uid) = st.view_my_profile {
            self.open_profile(uid, false);
        }
        if let Some(tok) = st.sign_in_token {
            self.sign_in_with_token(&tok);
        }
        if st.logout {
            self.logout(ctx);
        }
        if st.refresh_library {
            self.trigger_likes(false);
            self.trigger_playlists();
            let msg = tr(self.config.language).toast_syncing_library;
            self.show_toast(ctx, ToastKind::Info, msg);
        }
        if st.language_changed {
            if let Some(ref tray) = self.tray {
                tray.set_language(self.config.language);
            }
        }
        if st.config_changed {
            self.save_config();
            if headless_config_snapshot(&self.config) != prev_headless_cfg {
                self.sync_headless();
            }
        }
        if st.test_proxy && !self.network_test_busy {
            self.network_test_busy = true;
            self.network_test_result = Some("正在测试连接…".to_string());
            let tx = self.event_tx.clone();
            let repaint = self.egui_ctx.clone();
            let mode = self.config.network_proxy_mode;
            let proxy_url = self.config.network_proxy_url.clone();
            self.rt.spawn(async move {
                let result = match crate::api::build_proxy_test_client(mode, &proxy_url) {
                    Ok(client) => match client.get(crate::api::SC_BASE_URL).send().await {
                        Ok(response) if response.status().is_success() => {
                            format!("连接成功：SoundCloud 返回 HTTP {}", response.status())
                        }
                        Ok(response) => format!("连接失败：SoundCloud 返回 HTTP {}", response.status()),
                        Err(error) => format!("连接失败：{error}"),
                    },
                    Err(error) => format!("连接失败：{error}"),
                };
                let _ = tx.send(AppEvent::ProxyTestResult(result));
                repaint.request_repaint();
            });
        }
        if st.reset_taste_profile {
            self.discover_reset_taste(ctx); // [smart-radio]
        }

        // [library] Drain widget actions, render playlist dialogs, and persist session/history.
        let lib_downloading = self.finish_library_frame(ctx, now, &snap);

        // ── 5. Frameless Window Controls + Toast Overlay ─────────────────────
        render_window_controls(ctx, self.frameless, self.config.language);
        let toast_active = self.render_toast(ctx, now);

        // ── 6. Ultra-Low-CPU Frame Pacing ────────────────────────────────────
        // Never uses ControlFlow::Poll; idles at 0.0% CPU when paused or in System Tray.
        // When the window is visible but not focused (user is in another app), nobody is
        // interacting with it: drop to a much slower cadence so weak PCs stay responsive.
        crate::ui::widgets::set_low_spec_enabled(self.config.low_spec); // [opt-07]
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if self.is_buffering || crossfading || accent_shifting || sheet_animating {
            let ms = if !focused {
                100
            } else if self.config.low_spec {
                66
            } else {
                33
            };
            ctx.request_repaint_after(Duration::from_millis(ms));
        } else if snap.is_playing {
            if !focused {
                // Progress bar / clock only need ~1 update per second.
                ctx.request_repaint_after(Duration::from_millis(1000));
            } else if self.config.low_spec {
                // [opt-07] Match audio-watcher's 450ms clock tick in Low-Spec mode.
                ctx.request_repaint_after(Duration::from_millis(450));
            } else if self.config.backdrop_style == BackdropStyle::Kawarp {
                ctx.request_repaint_after(Duration::from_millis(66));
            } else {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        } else if toast_active {
            ctx.request_repaint_after(Duration::from_millis(if self.config.low_spec {
                100
            } else {
                66
            }));
        } else if lib_downloading {
            ctx.request_repaint_after(Duration::from_millis(if self.config.low_spec {
                250
            } else {
                66
            }));
        } else if sleep_status.is_some() && focused {
            ctx.request_repaint_after(Duration::from_millis(1000)); // [audio]
        }
    }
}
