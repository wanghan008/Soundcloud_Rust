#![allow(dead_code)]

//! Shared Pure-Rust Core Engine (`libmotly_core.so`) + Thread-Safe Panic-Safe JNI Bridge
//! for MotlySCL Android.
//!
//! Mounts the Desktop Pure-Rust modules directly via `#[path]` so 100% of MotlySCL's
//! SoundCloud `api-v2` + OAuth gateway client, YouTube Music official resolver, keyless
//! Spotify/YouTube link importer, Smart Radio `TasteProfile` + `RDAMVM` Automix engine,
//! HLS `AES-128-CBC` decryptor, MPEG-TS unwrapper, lock-free Native Ad Shield, LRCLib
//! synced lyrics, and `AudioCache` / `offline` pin store compile directly into `libmotly_core.so`
//! with zero code duplication.

#[path = "../../../desktop/src/i18n.rs"]
pub mod i18n;

#[path = "../../../desktop/src/models.rs"]
pub mod models;

pub mod config;

#[path = "../../../desktop/src/api/mod.rs"]
pub mod api;

#[path = "../../../desktop/src/library/mod.rs"]
pub mod library;

pub mod audio;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use jni::objects::{JClass, JString};
use jni::sys::jstring;
use jni::JNIEnv;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::api::discover::{ChartKind, Resolved, CHART_GENRES};
use crate::api::external_import::{
    is_imported_playlist_id, load_imported_playlists, remove_imported_playlist,
    save_imported_playlists_background, upsert_imported_playlist,
};
use crate::api::lyrics::{fetch_lyrics_for_track, LyricsPayload};
use crate::api::oauth_login::{fetch_scnative_me, login_candidate_hosts, OAuthLoginMode};
use crate::api::smart_radio::{
    format_home_hero_subtitle, format_settings_taste_summary, format_smart_mix_toast,
    publish_global_summary, SmartRadioRequest, TasteProfile,
};
use crate::api::SoundCloudClient;
use crate::audio::cache::{register_live, AudioCache, DiskStreamSink};
use crate::config::{
    extract_smart_token, normalize_oauth_api_host, register_android_paths, resolve_app_paths,
    AppConfig,
};
use crate::i18n::Language;
use crate::library::history::History;
use crate::library::session::{repeat_from_u8, SessionState};
use crate::library::{enqueue_write_deferred, unix_now, write_atomic, LibraryEvent};
use crate::models::{Playlist, Track, User};

static PREPARE_GENERATION: AtomicU64 = AtomicU64::new(1);
static CORE_STATE: OnceLock<CoreState> = OnceLock::new();

struct InnerState {
    files_dir: PathBuf,
    cache_dir: PathBuf,
    cfg_path: PathBuf,
    user_path: PathBuf,
    session_path: PathBuf,
    history_path: PathBuf,
    taste_path: PathBuf,
    imported_path: PathBuf,
    config: AppConfig,
    user: Option<User>,
    history: History,
    taste: TasteProfile,
    playlists: Vec<Playlist>,
    likes: Vec<Track>,
    liked_ids: HashSet<u64>,
    imported_playlists: Vec<Playlist>,
    chart_fallback: Vec<Track>,
    audio_cache: AudioCache,
}

pub struct CoreState {
    runtime: tokio::runtime::Runtime,
    client: SoundCloudClient,
    inner: Mutex<InnerState>,
    inflight_prepares: tokio::sync::Mutex<HashMap<u64, Arc<Notify>>>,
}

#[derive(Debug, Deserialize)]
struct StartOAuthDto {
    url: String,
    #[serde(alias = "loginRequestId", alias = "login_request_id")]
    login_request_id: String,
}

#[derive(Debug, Deserialize)]
struct PollOAuthDto {
    status: String,
    #[serde(alias = "session_id", alias = "sessionId")]
    session_id: Option<String>,
    error: Option<String>,
}

fn ok_json(data: Value) -> String {
    json!({
        "ok": true,
        "data": data,
    })
    .to_string()
}

fn err_json(msg: &str) -> String {
    json!({
        "ok": false,
        "error": msg,
    })
    .to_string()
}

fn panic_payload_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        format!("Rust panic: {s}")
    } else if let Some(s) = payload.downcast_ref::<String>() {
        format!("Rust panic: {s}")
    } else {
        "Rust panic across JNI boundary".to_string()
    }
}

fn load_cached_user(path: &Path) -> Option<User> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice::<User>(&bytes).ok()
}

fn save_cached_user(path: &Path, user: Option<&User>) {
    match user {
        Some(u) => {
            if let Ok(bytes) = serde_json::to_vec(u) {
                let _ = write_atomic(path, &bytes);
            }
        }
        None => {
            let _ = fs::remove_file(path);
        }
    }
}

fn build_inner_state(files_dir: PathBuf, cache_dir: PathBuf) -> InnerState {
    register_android_paths(files_dir.clone(), cache_dir.clone());
    let (cfg_path, audio_cache_dir) = resolve_app_paths();
    let base_dir = cfg_path
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| files_dir.clone());

    let user_path = base_dir.join("user.json");
    let session_path = base_dir.join("session.json");
    let history_path = base_dir.join("history.json");
    let taste_path = base_dir.join("taste.json");
    let imported_path = base_dir.join("imported_playlists.json");

    let config = AppConfig::load_from(&cfg_path);
    let has_creds = config.oauth_token.is_some() || config.oauth_session_id.is_some();
    let user = if has_creds {
        load_cached_user(&user_path)
    } else {
        let _ = fs::remove_file(&user_path);
        None
    };

    let history = History::load(&history_path);
    let taste = TasteProfile::load(&taste_path);
    publish_global_summary(taste.summary(unix_now()));
    let imported_playlists = load_imported_playlists(&imported_path);

    let audio_cache = AudioCache::new(audio_cache_dir);
    crate::library::offline::init(audio_cache.pinned_dir.clone());

    InnerState {
        files_dir,
        cache_dir,
        cfg_path,
        user_path,
        session_path,
        history_path,
        taste_path,
        imported_path,
        config,
        user,
        history,
        taste,
        playlists: Vec::new(),
        likes: Vec::new(),
        liked_ids: HashSet::new(),
        imported_playlists,
        chart_fallback: Vec::new(),
        audio_cache,
    }
}

/// Initializes (or idempotently rebinds) the global `CoreState` singleton.
pub fn init_core(files_dir: PathBuf, cache_dir: PathBuf) -> Result<Value, String> {
    if let Some(existing) = CORE_STATE.get() {
        let needs_rebind = {
            let guard = existing.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.files_dir != files_dir || guard.cache_dir != cache_dir
        };
        if needs_rebind {
            let fresh = build_inner_state(files_dir, cache_dir);
            let tok = fresh.config.oauth_token.clone();
            let sid = fresh.config.oauth_session_id.clone();
            let host = fresh.config.oauth_api_host.clone();
            let uid = fresh.user.as_ref().map(|u| u.id);
            {
                let mut guard = existing.inner.lock().unwrap_or_else(|e| e.into_inner());
                *guard = fresh;
            }
            let client = existing.client.clone();
            existing.runtime.block_on(async move {
                client.set_oauth_token(tok).await;
                client.set_oauth_session_id(sid).await;
                client.set_oauth_api_host(host).await;
                client.set_user_id(uid).await;
            });
        }
        return Ok(json!({ "initialized": true }));
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("motly-core")
        .enable_all()
        .build()
        .map_err(|e| format!("Failed to build Tokio runtime: {e}"))?;

    let fresh = build_inner_state(files_dir, cache_dir);
    let client = SoundCloudClient::new(
        fresh.config.oauth_token.clone(),
        fresh.config.client_id.clone(),
    )?;
    let sid = fresh.config.oauth_session_id.clone();
    let host = fresh.config.oauth_api_host.clone();
    let uid = fresh.user.as_ref().map(|u| u.id);

    runtime.block_on(async {
        client.set_oauth_session_id(sid).await;
        client.set_oauth_api_host(host).await;
        client.set_user_id(uid).await;
    });

    let state = CoreState {
        runtime,
        client,
        inner: Mutex::new(fresh),
        inflight_prepares: tokio::sync::Mutex::new(HashMap::new()),
    };

    let _ = CORE_STATE.set(state);
    Ok(json!({ "initialized": true }))
}

fn core_state() -> Result<&'static CoreState, String> {
    CORE_STATE
        .get()
        .ok_or_else(|| "MotlyCore not initialized — call nativeInit first".to_string())
}

fn taste_summary_json(taste: &TasteProfile, lang: Language, now: u64) -> Value {
    let s = taste.summary(now);
    json!({
        "favorite_artists": s.favorite_artists,
        "total_artists": s.total_artists,
        "completed_tracks": s.completed_tracks,
        "total_fast_skips": s.total_fast_skips,
        "hero_subtitle": format_home_hero_subtitle(lang, s),
        "settings_subtitle": format_settings_taste_summary(lang, s),
    })
}

fn sync_liked_flags(tracks: &mut [Track], liked_ids: &HashSet<u64>) {
    if liked_ids.is_empty() {
        return;
    }
    for t in tracks {
        if liked_ids.contains(&t.id) {
            t.liked = true;
        }
    }
}

fn sync_client_id_if_updated(state: &CoreState, cid: Option<String>) {
    let Some(new_cid) = cid.filter(|c| !c.is_empty()) else {
        return;
    };
    let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    if guard.config.client_id.as_deref() != Some(new_cid.as_str()) {
        guard.config.client_id = Some(new_cid);
        let cfg_path = guard.cfg_path.clone();
        guard.config.save_to_background(cfg_path);
    }
}

fn merge_json_objects(target: &mut Value, patch: Value) {
    if let (Value::Object(dst), Value::Object(src)) = (target, patch) {
        for (k, v) in src {
            dst.insert(k, v);
        }
    }
}

struct InflightCleanup {
    state: &'static CoreState,
    track_id: u64,
}

impl Drop for InflightCleanup {
    fn drop(&mut self) {
        let state = self.state;
        let tid = self.track_id;
        if let Ok(mut map) = state.inflight_prepares.try_lock() {
            if let Some(n) = map.remove(&tid) {
                n.notify_waiters();
            }
        } else {
            state.runtime.spawn(async move {
                let mut map = state.inflight_prepares.lock().await;
                if let Some(n) = map.remove(&tid) {
                    n.notify_waiters();
                }
            });
        }
    }
}

async fn prepare_track_cached_or_stream(
    state: &'static CoreState,
    track_id: u64,
    duration_ms: u64,
    prefer_hq_override: Option<bool>,
) -> Result<Value, String> {
    if track_id == 0 {
        return Err("Invalid track_id (0)".to_string());
    }

    let (cache, prefer_hq, limit_mb) = {
        let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        (
            guard.audio_cache.clone(),
            prefer_hq_override.unwrap_or(guard.config.prefer_hq),
            guard.config.audio_cache_limit_mb,
        )
    };

    // 1. Instant 0ms disk hit (checks pinned `cache/offline` FIRST, then LRU `.audio` cache).
    if let Some(valid_path) = cache.resolve_valid_cached(track_id) {
        let q = cache.read_quality(track_id);
        return Ok(json!({
            "local_path": valid_path.to_string_lossy(),
            "quality": q.badge(),
            "is_preview": q.is_preview(),
            "cached": true,
        }));
    }

    // Coalesce concurrent prepare_track requests for the same track_id.
    let waiter = {
        let mut inflight = state.inflight_prepares.lock().await;
        if let Some(existing) = inflight.get(&track_id).cloned() {
            Some(existing)
        } else {
            let notify = Arc::new(Notify::new());
            inflight.insert(track_id, notify);
            None
        }
    };

    if let Some(notify) = waiter {
        notify.notified().await;
        if let Some(valid_path) = cache.resolve_valid_cached(track_id) {
            let q = cache.read_quality(track_id);
            return Ok(json!({
                "local_path": valid_path.to_string_lossy(),
                "quality": q.badge(),
                "is_preview": q.is_preview(),
                "cached": true,
            }));
        }
    }

    let _cleanup = InflightCleanup { state, track_id };

    // 2. Stream, strip HLS ad pods, decrypt AES-128-CBC, and unwrap MPEG-TS directly to disk.
    let seq = PREPARE_GENERATION.fetch_add(1, Ordering::Relaxed);
    let part_path = cache.part_path(track_id, seq);
    let guard = register_live(track_id, part_path.clone());
    let sink = DiskStreamSink::create(part_path.clone(), guard.live.clone())?;
    let duration_secs = if duration_ms > 0 {
        duration_ms as f64 / 1000.0
    } else {
        0.0
    };

    let outcome = match state
        .client
        .stream_track_from_offset(track_id, prefer_hq, 0.0, duration_secs, &sink)
        .await
    {
        Ok(o) => o,
        Err(e) => {
            let _ = fs::remove_file(&part_path);
            let mut map = state.inflight_prepares.lock().await;
            if let Some(n) = map.remove(&track_id) {
                n.notify_waiters();
            }
            return Err(e);
        }
    };

    sync_client_id_if_updated(state, state.client.current_client_id().await);

    let is_preview = outcome.quality.is_preview() || guard.live.is_preview();
    let target_path = if is_preview || !outcome.is_complete_from_zero {
        cache.dir.join(format!("preview_{track_id}.tmp"))
    } else {
        cache.track_path(track_id)
    };

    if is_preview || !outcome.is_complete_from_zero {
        let _ = fs::remove_file(&target_path);
    }

    if let Err(e) = sink.finalize_to(&target_path) {
        let _ = fs::remove_file(&part_path);
        let mut map = state.inflight_prepares.lock().await;
        if let Some(n) = map.remove(&track_id) {
            n.notify_waiters();
        }
        return Err(e);
    }

    guard.complete();

    if !is_preview && outcome.is_complete_from_zero {
        cache.write_quality(track_id, outcome.quality);
        cache.enforce_limit(limit_mb, Some(track_id));
    }

    {
        let mut map = state.inflight_prepares.lock().await;
        if let Some(n) = map.remove(&track_id) {
            n.notify_waiters();
        }
    }

    let resolved_ms = outcome
        .resolved_duration_secs
        .filter(|&d| d.is_finite() && d > 0.0)
        .map(|d| (d * 1000.0).round() as u64);

    Ok(json!({
        "local_path": target_path.to_string_lossy(),
        "quality": outcome.quality.badge(),
        "is_preview": is_preview,
        "resolved_duration_ms": resolved_ms,
        "cached": false,
        "adblock_blocked": crate::api::adblock::blocked_ads_count(),
    }))
}

async fn dispatch_async(state: &'static CoreState, req: Value) -> Result<Value, String> {
    let cmd = req
        .get("cmd")
        .and_then(Value::as_str)
        .ok_or_else(|| "Missing 'cmd' field in request JSON".to_string())?;

    match cmd {
        "bootstrap" => {
            let now = unix_now();
            let (offline_entries, offline_bytes) = crate::library::offline::snapshot();
            let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
            let session = SessionState::load(&guard.session_path);
            let (cache_bytes, cache_tracks) = guard.audio_cache.stats();
            let genres: Vec<Value> = CHART_GENRES
                .iter()
                .enumerate()
                .map(|(idx, (label, tag))| {
                    let display = if idx == 0 {
                        match guard.config.language {
                            Language::English => "All Music",
                            Language::Vietnamese => "Tất cả thể loại",
                            Language::Chinese => "全部音乐",
                        }
                    } else {
                        *label
                    };
                    json!({ "index": idx, "label": display, "tag": tag })
                })
                .collect();

            Ok(json!({
                "config": guard.config,
                "user": guard.user,
                "session": session,
                "history": guard.history.entries,
                "playlists": guard.playlists,
                "imported_playlists": guard.imported_playlists,
                "offline_entries": offline_entries,
                "offline_bytes": offline_bytes,
                "cache_bytes": cache_bytes,
                "cache_tracks": cache_tracks,
                "adblock_blocked": crate::api::adblock::blocked_ads_count(),
                "taste_summary": taste_summary_json(&guard.taste, guard.config.language, now),
                "chart_genres": genres,
            }))
        }

        "verify_session" => {
            let has_creds = state.client.has_direct_token().await
                || state.client.current_session_id().await.is_some();
            if !has_creds {
                return Ok(json!({ "user": Value::Null }));
            }
            let user = state.client.verify_token_and_fetch_me().await?;
            sync_client_id_if_updated(state, state.client.current_client_id().await);
            {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                save_cached_user(&guard.user_path, Some(&user));
                guard.user = Some(user.clone());
            }
            Ok(json!({ "user": user }))
        }

        "search_tracks" => {
            let query = req
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let offset = req.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let limit = req
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(20)
                .clamp(1, 50) as usize;

            let (default_src, lang, liked_ids) = {
                let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                (
                    guard.config.search_source,
                    guard.config.language,
                    guard.liked_ids.clone(),
                )
            };
            let source_str = req.get("source").and_then(Value::as_str).unwrap_or("");
            let use_sc = if source_str.eq_ignore_ascii_case("soundcloud") {
                true
            } else if source_str.eq_ignore_ascii_case("yt_music") {
                false
            } else {
                matches!(default_src, crate::models::SearchSource::SoundCloud)
            };
            let hl = match lang {
                Language::Vietnamese => "vi",
                Language::English => "en",
                Language::Chinese => "zh-CN",
            };

            let (mut tracks, has_more) = if use_sc {
                state.client.search_tracks(&query, limit, offset).await?
            } else {
                state
                    .client
                    .search_ytm_official_tracks(&query, limit, offset, hl)
                    .await?
            };
            sync_client_id_if_updated(state, state.client.current_client_id().await);
            sync_liked_flags(&mut tracks, &liked_ids);

            Ok(json!({
                "tracks": tracks,
                "has_more": has_more,
                "adblock_blocked": crate::api::adblock::blocked_ads_count(),
            }))
        }

        "search_playlists" => {
            let query = req
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let offset = req.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let (default_src, lang) = {
                let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                (guard.config.search_source, guard.config.language)
            };
            let source_str = req.get("source").and_then(Value::as_str).unwrap_or("");
            let use_sc = if source_str.eq_ignore_ascii_case("soundcloud") {
                true
            } else if source_str.eq_ignore_ascii_case("yt_music") {
                false
            } else {
                matches!(default_src, crate::models::SearchSource::SoundCloud)
            };
            let hl = match lang {
                Language::Vietnamese => "vi",
                Language::English => "en",
                Language::Chinese => "zh-CN",
            };

            let (playlists, has_more) = if use_sc {
                state.client.search_playlists_and_albums(&query, offset).await?
            } else {
                state
                    .client
                    .search_ytm_official_playlists(&query, offset, hl)
                    .await?
            };
            sync_client_id_if_updated(state, state.client.current_client_id().await);
            Ok(json!({ "playlists": playlists, "has_more": has_more }))
        }

        "search_users" => {
            let query = req
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let offset = req.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let limit = req
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(20)
                .clamp(1, 50) as usize;
            let (users, has_more) = state.client.search_users(&query, limit, offset).await?;
            sync_client_id_if_updated(state, state.client.current_client_id().await);
            Ok(json!({ "users": users, "has_more": has_more }))
        }

        "resolve_url" => {
            let url = req
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if url.is_empty() {
                return Err("Empty URL".to_string());
            }
            let auto_save = req.get("auto_save").and_then(Value::as_bool).unwrap_or(true);
            let resolved = state.client.resolve_any_music_url(&url).await?;
            sync_client_id_if_updated(state, state.client.current_client_id().await);

            match resolved {
                Resolved::Track(mut track) => {
                    let liked_ids = {
                        let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                        guard.liked_ids.clone()
                    };
                    if liked_ids.contains(&track.id) {
                        track.liked = true;
                    }
                    Ok(json!({ "kind": "track", "track": track }))
                }
                Resolved::Playlist(mut pl) => {
                    let is_imp = is_imported_playlist_id(pl.id);
                    let mut saved_list = None;
                    {
                        let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                        sync_liked_flags(&mut pl.tracks, &guard.liked_ids);
                        if is_imp && auto_save && !pl.tracks.is_empty() {
                            upsert_imported_playlist(&mut guard.imported_playlists, (*pl).clone());
                            save_imported_playlists_background(
                                &guard.imported_path,
                                &guard.imported_playlists,
                            );
                            saved_list = Some(guard.imported_playlists.clone());
                        }
                    }
                    Ok(json!({
                        "kind": "playlist",
                        "playlist": pl,
                        "is_imported": is_imp,
                        "imported_playlists": saved_list,
                    }))
                }
                Resolved::User(user_id) => Ok(json!({ "kind": "user", "user_id": user_id })),
            }
        }

        "fetch_home" => {
            let section = req
                .get("section")
                .and_then(Value::as_str)
                .unwrap_or("charts");
            let next_href = req
                .get("next_href")
                .and_then(Value::as_str)
                .map(str::to_string)
                .filter(|s| !s.is_empty());

            if section.eq_ignore_ascii_case("stream") {
                let (mut tracks, next) =
                    state.client.fetch_stream_page(next_href.as_deref()).await?;
                let liked_ids = {
                    let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                    guard.liked_ids.clone()
                };
                sync_liked_flags(&mut tracks, &liked_ids);
                return Ok(json!({
                    "section": "stream",
                    "tracks": tracks,
                    "next_href": next,
                }));
            }

            let genre = req
                .get("genre")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min((CHART_GENRES.len() - 1) as u64) as usize;
            let kind_str = req
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("trending");
            let chart_kind = if kind_str.eq_ignore_ascii_case("newest") {
                ChartKind::Newest
            } else {
                ChartKind::Trending
            };
            let (mut tracks, next) = state
                .client
                .fetch_chart_page(chart_kind, genre, next_href.as_deref())
                .await?;
            sync_client_id_if_updated(state, state.client.current_client_id().await);
            {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                sync_liked_flags(&mut tracks, &guard.liked_ids);
                if genre == 0 && next_href.is_none() && !tracks.is_empty() {
                    guard.chart_fallback = tracks.iter().take(20).cloned().collect();
                }
            }
            Ok(json!({
                "section": "charts",
                "tracks": tracks,
                "next_href": next,
                "genre": genre,
                "kind": kind_str,
            }))
        }

        "start_smart_mix" => {
            let now = unix_now();
            let (mut smart_req, lang, liked_ids) = {
                let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                let (offline_entries, _) = crate::library::offline::snapshot();
                let mut fallback = guard.chart_fallback.clone();
                if fallback.is_empty() {
                    fallback.extend(offline_entries.into_iter().map(|e| e.track));
                }
                let r = SmartRadioRequest::from_app_state(
                    None,
                    &[],
                    &guard.history,
                    &guard.likes,
                    &fallback,
                    &guard.taste,
                    now,
                );
                (r, guard.config.language, guard.liked_ids.clone())
            };

            let mut cold_charts = Vec::new();
            if smart_req.seeds.is_empty() {
                if let Ok((charts, _)) = state
                    .client
                    .fetch_chart_page(ChartKind::Trending, 0, None)
                    .await
                {
                    cold_charts = charts;
                    let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                    if !cold_charts.is_empty() {
                        guard.chart_fallback = cold_charts.iter().take(20).cloned().collect();
                    }
                    smart_req = SmartRadioRequest::from_app_state(
                        None,
                        &[],
                        &guard.history,
                        &guard.likes,
                        &cold_charts,
                        &guard.taste,
                        now,
                    );
                }
            }

            let mut tracks = match state.client.fetch_smart_radio_tracks(&smart_req).await {
                Ok(list) if !list.is_empty() => list,
                Ok(_) | Err(_) if !cold_charts.is_empty() => cold_charts,
                Err(e) => return Err(e),
                Ok(list) => list,
            };
            sync_liked_flags(&mut tracks, &liked_ids);
            let toast = format_smart_mix_toast(lang, tracks.len());
            Ok(json!({ "tracks": tracks, "toast": toast }))
        }

        "fetch_smart_radio" => {
            let queue: Vec<Track> = req
                .get("queue")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let queue_index = req
                .get("queue_index")
                .and_then(Value::as_u64)
                .map(|i| i as usize);
            let explicit_seed: Option<Track> = req
                .get("seed_track")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok());

            let primary_ref = explicit_seed
                .as_ref()
                .or_else(|| queue_index.and_then(|idx| queue.get(idx)))
                .or_else(|| queue.last());

            let now = unix_now();
            let (smart_req, liked_ids) = {
                let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                let r = SmartRadioRequest::from_app_state(
                    primary_ref,
                    &queue,
                    &guard.history,
                    &guard.likes,
                    &guard.chart_fallback,
                    &guard.taste,
                    now,
                );
                (r, guard.liked_ids.clone())
            };

            let mut tracks = state.client.fetch_smart_radio_tracks(&smart_req).await?;
            sync_liked_flags(&mut tracks, &liked_ids);
            Ok(json!({ "tracks": tracks }))
        }

        "record_listen" => {
            let track: Track = serde_json::from_value(
                req.get("track")
                    .cloned()
                    .ok_or_else(|| "Missing 'track' field".to_string())?,
            )
            .map_err(|e| format!("Invalid track JSON: {e}"))?;
            let listened_secs = req
                .get("listened_secs")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let completed = req
                .get("completed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let now = unix_now();

            let summary_val = {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .taste
                    .record_listen(&track, listened_secs, completed, now);
                let taste_path = guard.taste_path.clone();
                guard.taste.save_background(&taste_path, now);
                let s = guard.taste.summary(now);
                publish_global_summary(s);
                taste_summary_json(&guard.taste, guard.config.language, now)
            };
            Ok(json!({ "taste_summary": summary_val }))
        }

        "reset_taste" => {
            let now = unix_now();
            let summary_val = {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.taste.clear();
                let taste_path = guard.taste_path.clone();
                guard.taste.save_background(&taste_path, now);
                let s = guard.taste.summary(now);
                publish_global_summary(s);
                taste_summary_json(&guard.taste, guard.config.language, now)
            };
            Ok(json!({ "taste_summary": summary_val }))
        }

        "prepare_track" => {
            let track_id = req
                .get("track_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Missing 'track_id'".to_string())?;
            let duration_ms = req.get("duration_ms").and_then(Value::as_u64).unwrap_or(0);
            let prefer_hq = req.get("prefer_hq").and_then(Value::as_bool);
            prepare_track_cached_or_stream(state, track_id, duration_ms, prefer_hq).await
        }

        "fetch_lyrics" => {
            let (title, artist, duration_ms) = if let Some(t_val) = req.get("track") {
                let t: Track = serde_json::from_value(t_val.clone())
                    .map_err(|e| format!("Invalid track JSON: {e}"))?;
                (t.title, t.artist, t.duration_ms)
            } else {
                let title = req
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let artist = req
                    .get("artist")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let dur = req.get("duration_ms").and_then(Value::as_u64).unwrap_or(0);
                (title, artist, dur)
            };

            let payload = fetch_lyrics_for_track(&title, &artist, duration_ms).await?;
            let res = match payload {
                LyricsPayload::Synced(lines) => {
                    let arr: Vec<Value> = lines
                        .into_iter()
                        .map(|l| json!({ "time_secs": l.time_secs, "text": l.text }))
                        .collect();
                    json!({ "kind": "synced", "lines": arr })
                }
                LyricsPayload::Plain(lines) => json!({ "kind": "plain", "lines": lines }),
                LyricsPayload::Instrumental => json!({ "kind": "instrumental", "lines": [] }),
                LyricsPayload::NotFound => json!({ "kind": "not_found", "lines": [] }),
            };
            Ok(res)
        }

        "fetch_waveform" => {
            let track_id = req
                .get("track_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Missing 'track_id'".to_string())?;
            let bars = state.client.fetch_waveform_bars(track_id).await?;
            Ok(json!({ "track_id": track_id, "bars": bars }))
        }

        "fetch_artist" => {
            let user_id = req
                .get("user_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Missing 'user_id'".to_string())?;
            let (prof_res, pop_res, tr_res, pl_res) = tokio::join!(
                state.client.fetch_user_profile(user_id),
                state.client.fetch_user_top_tracks(user_id),
                state.client.fetch_user_tracks(user_id, None),
                state.client.fetch_user_playlists(user_id),
            );
            let profile = prof_res?;
            let mut popular = pop_res.unwrap_or_default();
            let (mut tracks, tracks_next) = tr_res.unwrap_or_default();
            let playlists = pl_res.unwrap_or_default();
            {
                let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                sync_liked_flags(&mut popular, &guard.liked_ids);
                sync_liked_flags(&mut tracks, &guard.liked_ids);
            }
            Ok(json!({
                "profile": profile,
                "popular": popular,
                "tracks": tracks,
                "tracks_next": tracks_next,
                "playlists": playlists,
            }))
        }

        "toggle_follow" => {
            let target_id = req
                .get("user_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Missing 'user_id'".to_string())?;
            let follow = req
                .get("follow")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let my_id = {
                let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .user
                    .as_ref()
                    .map(|u| u.id)
                    .ok_or_else(|| "Sign in required to follow creators".to_string())?
            };
            state
                .client
                .set_user_followed(my_id, target_id, follow)
                .await?;
            Ok(json!({ "user_id": target_id, "is_following": follow }))
        }

        "fetch_likes" => {
            let next_href = req
                .get("next_href")
                .and_then(Value::as_str)
                .map(str::to_string)
                .filter(|s| !s.is_empty());
            let append = next_href.is_some();
            let uid = {
                let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .user
                    .as_ref()
                    .map(|u| u.id)
                    .ok_or_else(|| "Sign in to load liked tracks".to_string())?
            };
            let (tracks, next) = state.client.fetch_likes(uid, next_href.as_deref()).await?;
            {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                if !append {
                    guard.likes.clear();
                    guard.liked_ids.clear();
                }
                for t in &tracks {
                    guard.liked_ids.insert(t.id);
                    if !guard.likes.iter().any(|existing| existing.id == t.id) {
                        guard.likes.push(t.clone());
                    }
                }
            }
            Ok(json!({ "tracks": tracks, "next_href": next }))
        }

        "toggle_like" => {
            let track_opt: Option<Track> = req
                .get("track")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok());
            let track_id = req
                .get("track_id")
                .and_then(Value::as_u64)
                .or_else(|| track_opt.as_ref().map(|t| t.id))
                .ok_or_else(|| "Missing 'track_id'".to_string())?;
            let liked = req
                .get("liked")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let uid = {
                let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .user
                    .as_ref()
                    .map(|u| u.id)
                    .ok_or_else(|| "Sign in to like tracks".to_string())?
            };
            state.client.set_track_liked(uid, track_id, liked).await?;
            crate::library::offline::apply_like(track_id, liked);

            let now = unix_now();
            {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                if liked {
                    guard.liked_ids.insert(track_id);
                    if let Some(mut t) = track_opt.clone() {
                        t.liked = true;
                        if !guard.likes.iter().any(|x| x.id == track_id) {
                            guard.likes.insert(0, t);
                        }
                    }
                } else {
                    guard.liked_ids.remove(&track_id);
                    guard.likes.retain(|x| x.id != track_id);
                }
                if guard.history.apply_like(track_id, liked) {
                    let h_snap = guard.history.clone();
                    let h_path = guard.history_path.clone();
                    enqueue_write_deferred(h_path, move || h_snap.to_json().ok());
                }
                guard
                    .taste
                    .record_like(track_opt.as_ref(), track_id, liked, now);
                let t_path = guard.taste_path.clone();
                guard.taste.save_background(&t_path, now);
                publish_global_summary(guard.taste.summary(now));
            }
            Ok(json!({ "track_id": track_id, "liked": liked }))
        }

        "fetch_playlists" => {
            let uid = {
                let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .user
                    .as_ref()
                    .map(|u| u.id)
                    .ok_or_else(|| "Sign in to browse playlists".to_string())?
            };
            let playlists = state.client.fetch_playlists(uid).await?;
            {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.playlists = playlists.clone();
            }
            Ok(json!({ "playlists": playlists }))
        }

        "fetch_playlist_tracks" => {
            let playlist_id = req
                .get("playlist_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Missing 'playlist_id'".to_string())?;
            let saved_imported = {
                let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .imported_playlists
                    .iter()
                    .find(|p| p.id == playlist_id && !p.tracks.is_empty())
                    .map(|p| p.tracks.clone())
            };
            if let Some(mut tracks) = saved_imported {
                let liked_ids = {
                    let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                    guard.liked_ids.clone()
                };
                sync_liked_flags(&mut tracks, &liked_ids);
                return Ok(json!({ "playlist_id": playlist_id, "tracks": tracks }));
            }

            let mut tracks = state.client.fetch_playlist_tracks(playlist_id).await?;
            {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                sync_liked_flags(&mut tracks, &guard.liked_ids);
                if let Some(pl) = guard.playlists.iter_mut().find(|p| p.id == playlist_id) {
                    pl.tracks = tracks.clone();
                    pl.track_count = pl.track_count.max(tracks.len());
                }
            }
            Ok(json!({ "playlist_id": playlist_id, "tracks": tracks }))
        }

        "create_playlist" => {
            let title = req
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if title.is_empty() {
                return Err("Playlist title cannot be empty".to_string());
            }
            let private = req
                .get("private")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let track_ids: Vec<u64> = req
                .get("track_ids")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let playlist = state
                .client
                .create_playlist(&title, &track_ids, private)
                .await?;
            {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.playlists.retain(|p| p.id != playlist.id);
                guard.playlists.insert(0, playlist.clone());
            }
            Ok(json!({ "playlist": playlist }))
        }

        "rename_playlist" => {
            let playlist_id = req
                .get("playlist_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Missing 'playlist_id'".to_string())?;
            let title = req
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if title.is_empty() {
                return Err("Playlist title cannot be empty".to_string());
            }
            if is_imported_playlist_id(playlist_id) {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(pl) = guard
                    .imported_playlists
                    .iter_mut()
                    .find(|p| p.id == playlist_id)
                {
                    pl.title = title.clone();
                    save_imported_playlists_background(
                        &guard.imported_path,
                        &guard.imported_playlists,
                    );
                }
                return Ok(json!({ "playlist_id": playlist_id, "title": title }));
            }
            state.client.rename_playlist(playlist_id, &title).await?;
            {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(pl) = guard.playlists.iter_mut().find(|p| p.id == playlist_id) {
                    pl.title = title.clone();
                }
            }
            Ok(json!({ "playlist_id": playlist_id, "title": title }))
        }

        "delete_playlist" => {
            let playlist_id = req
                .get("playlist_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Missing 'playlist_id'".to_string())?;
            if is_imported_playlist_id(playlist_id) {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                remove_imported_playlist(&mut guard.imported_playlists, playlist_id);
                save_imported_playlists_background(&guard.imported_path, &guard.imported_playlists);
                return Ok(json!({
                    "playlist_id": playlist_id,
                    "imported_playlists": guard.imported_playlists,
                }));
            }
            state.client.delete_playlist(playlist_id).await?;
            {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.playlists.retain(|p| p.id != playlist_id);
            }
            Ok(json!({ "playlist_id": playlist_id }))
        }

        "add_to_playlist" => {
            let playlist_id = req
                .get("playlist_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Missing 'playlist_id'".to_string())?;
            let track_ids: Vec<u64> = if let Some(arr) = req.get("track_ids") {
                serde_json::from_value(arr.clone()).unwrap_or_default()
            } else if let Some(tid) = req.get("track_id").and_then(Value::as_u64) {
                vec![tid]
            } else {
                Vec::new()
            };
            if track_ids.is_empty() {
                return Err("No track_ids provided".to_string());
            }
            let (appended, track_count) = state
                .client
                .add_tracks_to_playlist(playlist_id, &track_ids)
                .await?;
            Ok(json!({
                "playlist_id": playlist_id,
                "appended": appended,
                "track_count": track_count,
            }))
        }

        "remove_from_playlist" => {
            let playlist_id = req
                .get("playlist_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Missing 'playlist_id'".to_string())?;
            let track_id = req
                .get("track_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Missing 'track_id'".to_string())?;
            let track_count = state
                .client
                .remove_track_from_playlist(playlist_id, track_id)
                .await?;
            Ok(json!({ "playlist_id": playlist_id, "track_count": track_count }))
        }

        "save_imported_playlist" => {
            let pl: Playlist = serde_json::from_value(
                req.get("playlist")
                    .cloned()
                    .ok_or_else(|| "Missing 'playlist'".to_string())?,
            )
            .map_err(|e| format!("Invalid playlist JSON: {e}"))?;
            let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
            let added = upsert_imported_playlist(&mut guard.imported_playlists, pl);
            save_imported_playlists_background(&guard.imported_path, &guard.imported_playlists);
            Ok(json!({
                "added": added,
                "imported_playlists": guard.imported_playlists,
            }))
        }

        "record_history" => {
            let track: Track = serde_json::from_value(
                req.get("track")
                    .cloned()
                    .ok_or_else(|| "Missing 'track'".to_string())?,
            )
            .map_err(|e| format!("Invalid track JSON: {e}"))?;
            let now = unix_now();
            let entries = {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.history.record(&track, now);
                let snap = guard.history.clone();
                let path = guard.history_path.clone();
                enqueue_write_deferred(path, move || snap.to_json().ok());
                guard.history.entries.clone()
            };
            Ok(json!({ "history": entries }))
        }

        "clear_history" => {
            let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.history.clear();
            let snap = guard.history.clone();
            let path = guard.history_path.clone();
            enqueue_write_deferred(path, move || snap.to_json().ok());
            Ok(json!({ "cleared": true }))
        }

        "save_session" => {
            let queue: Vec<Track> = req
                .get("queue")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let queue_index = req
                .get("queue_index")
                .and_then(Value::as_u64)
                .map(|i| i as usize);
            let position_secs = req
                .get("position_secs")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let shuffle = req
                .get("shuffle")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let repeat_u8 = req.get("repeat").and_then(Value::as_u64).unwrap_or(0) as u8;
            let session = SessionState::capture(
                &queue,
                queue_index,
                position_secs,
                shuffle,
                repeat_from_u8(repeat_u8),
            );
            let path = {
                let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.session_path.clone()
            };
            enqueue_write_deferred(path, move || session.to_json().ok());
            Ok(json!({ "saved": true }))
        }

        "pin_offline" => {
            let tracks: Vec<Track> = if let Some(arr) = req.get("tracks") {
                serde_json::from_value(arr.clone())
                    .map_err(|e| format!("Invalid tracks JSON: {e}"))?
            } else if let Some(t) = req.get("track") {
                let single: Track = serde_json::from_value(t.clone())
                    .map_err(|e| format!("Invalid track JSON: {e}"))?;
                vec![single]
            } else {
                return Err("Missing 'tracks' or 'track'".to_string());
            };

            let (added, start_worker) = crate::library::offline::enqueue(tracks);
            if start_worker {
                let (cache_dir, prefer_hq) = {
                    let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                    (guard.audio_cache.dir.clone(), guard.config.prefer_hq)
                };
                let client = state.client.clone();
                let notify: Arc<dyn Fn(LibraryEvent) + Send + Sync> = Arc::new(|_ev| {});
                state.runtime.spawn(async move {
                    crate::library::offline::run_worker(client, cache_dir, prefer_hq, notify).await;
                });
            }
            let (running, waiting) = crate::library::offline::activity();
            let (offline_entries, offline_bytes) = crate::library::offline::snapshot();
            Ok(json!({
                "queued": added,
                "running": running,
                "waiting": waiting,
                "offline_entries": offline_entries,
                "offline_bytes": offline_bytes,
            }))
        }

        "unpin_offline" => {
            let track_id = req
                .get("track_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| "Missing 'track_id'".to_string())?;
            let removed = crate::library::offline::unpin(track_id);
            let (offline_entries, offline_bytes) = crate::library::offline::snapshot();
            Ok(json!({
                "removed": removed,
                "offline_entries": offline_entries,
                "offline_bytes": offline_bytes,
            }))
        }

        "unpin_all_offline" => {
            let removed = crate::library::offline::unpin_all();
            Ok(json!({
                "removed": removed,
                "offline_entries": [],
                "offline_bytes": 0,
            }))
        }

        "get_storage_stats" => {
            let (cache_bytes, cache_tracks, limit_mb) = {
                let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                let (b, c) = guard.audio_cache.stats();
                (b, c, guard.config.audio_cache_limit_mb)
            };
            let (offline_entries, offline_bytes) = crate::library::offline::snapshot();
            let (offline_running, offline_waiting) = crate::library::offline::activity();
            Ok(json!({
                "cache_bytes": cache_bytes,
                "cache_tracks": cache_tracks,
                "cache_limit_mb": limit_mb,
                "offline_entries": offline_entries,
                "offline_bytes": offline_bytes,
                "offline_running": offline_running,
                "offline_waiting": offline_waiting,
                "adblock_blocked": crate::api::adblock::blocked_ads_count(),
            }))
        }

        "clear_cache" => {
            let protected_id = req.get("protected_track_id").and_then(Value::as_u64);
            let cache = {
                let guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.audio_cache.clone()
            };
            let removed = cache.clear(protected_id)?;
            let (cache_bytes, cache_tracks) = cache.stats();
            Ok(json!({
                "removed": removed,
                "cache_bytes": cache_bytes,
                "cache_tracks": cache_tracks,
            }))
        }

        "start_oauth_login" => {
            let fallback_only = req
                .get("fallback_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mode = if fallback_only {
                OAuthLoginMode::FallbackOnly
            } else {
                OAuthLoginMode::PrimaryWithFallback
            };
            let http = state.client.http_client();
            let mut last_err = "Could not reach OAuth login endpoint".to_string();
            for &host in login_candidate_hosts(mode) {
                let endpoint = format!("{host}/auth/login");
                match http
                    .get(&endpoint)
                    .timeout(Duration::from_secs(8))
                    .send()
                    .await
                {
                    Ok(resp) if resp.status().is_success() => {
                        match resp.json::<StartOAuthDto>().await {
                            Ok(parsed) => {
                                return Ok(json!({
                                    "auth_url": parsed.url,
                                    "login_request_id": parsed.login_request_id,
                                    "api_host": host,
                                }));
                            }
                            Err(e) => {
                                last_err = format!("Login JSON decode error: {e}");
                            }
                        }
                    }
                    Ok(resp) => {
                        last_err = format!("Login endpoint HTTP {}", resp.status());
                    }
                    Err(e) => {
                        last_err = format!("Login network error: {e}");
                    }
                }
            }
            Err(last_err)
        }

        "poll_oauth_login" => {
            let login_request_id = req
                .get("login_request_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let raw_host = req
                .get("api_host")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if login_request_id.is_empty() {
                return Err("Missing 'login_request_id'".to_string());
            }
            let host = normalize_oauth_api_host(raw_host)
                .ok_or_else(|| "Disallowed OAuth API host".to_string())?;

            let status_url = format!(
                "{host}/auth/login/status?id={}",
                urlencoding::encode(login_request_id)
            );
            let http = state.client.http_client();
            let resp = http
                .get(&status_url)
                .timeout(Duration::from_secs(8))
                .send()
                .await
                .map_err(|e| format!("OAuth poll error: {e}"))?;
            if !resp.status().is_success() {
                return Ok(json!({ "status": "pending" }));
            }
            let st: PollOAuthDto = resp
                .json()
                .await
                .map_err(|e| format!("OAuth status JSON error: {e}"))?;

            match st.status.as_str() {
                "completed" => {
                    let session_id = st
                        .session_id
                        .filter(|s| !s.trim().is_empty())
                        .ok_or_else(|| "OAuth completed without session_id".to_string())?;
                    let user = fetch_scnative_me(&http, &host, &session_id).await?;

                    state.client.set_oauth_token(None).await;
                    state
                        .client
                        .set_oauth_session_id(Some(session_id.clone()))
                        .await;
                    state.client.set_oauth_api_host(Some(host.clone())).await;
                    state.client.set_user_id(Some(user.id)).await;

                    {
                        let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                        guard.config.oauth_token = None;
                        guard.config.oauth_session_id = Some(session_id);
                        guard.config.oauth_api_host = Some(host);
                        let cfg_path = guard.cfg_path.clone();
                        let _ = guard.config.save_to(&cfg_path);
                        save_cached_user(&guard.user_path, Some(&user));
                        guard.user = Some(user.clone());
                    }
                    Ok(json!({ "status": "completed", "user": user }))
                }
                "failed" | "expired" => Ok(json!({
                    "status": st.status,
                    "error": st.error.unwrap_or_else(|| "Browser sign-in expired".to_string()),
                })),
                _ => Ok(json!({ "status": "pending" })),
            }
        }

        "sign_in_token" => {
            let raw = req
                .get("token")
                .or_else(|| req.get("raw_token"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let token = extract_smart_token(raw)
                .ok_or_else(|| "Invalid token format — paste an oauth_token (2-...)".to_string())?;

            let cur_cid = state.client.current_client_id().await;
            let probe_client = SoundCloudClient::new(Some(token.clone()), cur_cid)?;
            let user = probe_client.verify_token_and_fetch_me().await?;
            let discovered_cid = probe_client.current_client_id().await;

            state.client.set_oauth_session_id(None).await;
            state.client.set_oauth_api_host(None).await;
            state.client.set_oauth_token(Some(token.clone())).await;
            state.client.set_user_id(Some(user.id)).await;

            {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.config.oauth_token = Some(token);
                guard.config.oauth_session_id = None;
                guard.config.oauth_api_host = None;
                if let Some(cid) = discovered_cid {
                    guard.config.client_id = Some(cid);
                }
                let cfg_path = guard.cfg_path.clone();
                let _ = guard.config.save_to(&cfg_path);
                save_cached_user(&guard.user_path, Some(&user));
                guard.user = Some(user.clone());
            }
            Ok(json!({ "user": user }))
        }

        "logout" => {
            let (old_sid, old_host) = {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                let sid = guard.config.oauth_session_id.take();
                let host = guard.config.oauth_api_host.take();
                guard.config.oauth_token = None;
                guard.user = None;
                guard.likes.clear();
                guard.liked_ids.clear();
                guard.playlists.clear();
                save_cached_user(&guard.user_path, None);
                let cfg_path = guard.cfg_path.clone();
                let _ = guard.config.save_to(&cfg_path);
                (sid, host)
            };

            state.client.set_oauth_token(None).await;
            state.client.set_oauth_session_id(None).await;
            state.client.set_oauth_api_host(None).await;
            state.client.set_user_id(None).await;

            if let Some(sid) = old_sid {
                let http = state.client.http_client();
                state.runtime.spawn(async move {
                    SoundCloudClient::logout_remote_session(http, sid, old_host).await;
                });
            }
            Ok(json!({ "logged_out": true }))
        }

        "save_config" => {
            let updated_cfg = {
                let mut guard = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(patch) = req.get("patch").cloned() {
                    let mut cur_val =
                        serde_json::to_value(&guard.config).unwrap_or_else(|_| json!({}));
                    // Preserve credentials unless explicitly altered via auth commands.
                    let prev_tok = guard.config.oauth_token.clone();
                    let prev_sid = guard.config.oauth_session_id.clone();
                    let prev_host = guard.config.oauth_api_host.clone();
                    let prev_cid = guard.config.client_id.clone();
                    merge_json_objects(&mut cur_val, patch);
                    let mut next: AppConfig = serde_json::from_value(cur_val)
                        .map_err(|e| format!("Invalid config patch: {e}"))?;
                    next.oauth_token = prev_tok;
                    next.oauth_session_id = prev_sid;
                    next.oauth_api_host = prev_host;
                    next.client_id = prev_cid;
                    next.sanitize();
                    guard.config = next;
                } else if let Some(full) = req.get("config").cloned() {
                    let prev_tok = guard.config.oauth_token.clone();
                    let prev_sid = guard.config.oauth_session_id.clone();
                    let prev_host = guard.config.oauth_api_host.clone();
                    let prev_cid = guard.config.client_id.clone();
                    let mut next: AppConfig = serde_json::from_value(full)
                        .map_err(|e| format!("Invalid config JSON: {e}"))?;
                    if next.oauth_token.is_none() {
                        next.oauth_token = prev_tok;
                    }
                    if next.oauth_session_id.is_none() {
                        next.oauth_session_id = prev_sid;
                    }
                    if next.oauth_api_host.is_none() {
                        next.oauth_api_host = prev_host;
                    }
                    if next.client_id.is_none() {
                        next.client_id = prev_cid;
                    }
                    next.sanitize();
                    guard.config = next;
                }
                let cfg_path = guard.cfg_path.clone();
                guard.config.save_to(&cfg_path)?;
                guard.config.clone()
            };
            Ok(json!({ "config": updated_cfg }))
        }

        other => Err(format!("Unknown MotlyCore command: '{other}'")),
    }
}

/// Pure-Rust JSON command entrypoint shared by JNI `nativeInvoke` and unit tests.
pub fn invoke_json_str(req_str: &str) -> String {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<Value, String> {
        let state = core_state()?;
        let req: Value =
            serde_json::from_str(req_str).map_err(|e| format!("Invalid request JSON: {e}"))?;
        state.runtime.block_on(dispatch_async(state, req))
    }));

    match result {
        Ok(Ok(data)) => ok_json(data),
        Ok(Err(err)) => err_json(&err),
        Err(panic_payload) => err_json(&panic_payload_message(panic_payload)),
    }
}

fn read_jstring(env: &mut JNIEnv<'_>, input: &JString<'_>) -> Result<String, String> {
    if input.is_null() {
        return Err("Null JString passed to JNI".to_string());
    }
    env.get_string(input)
        .map(Into::into)
        .map_err(|e| format!("JNI get_string error: {e}"))
}

fn make_jstring(env: &JNIEnv<'_>, output: &str) -> jstring {
    match env.new_string(output) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "system" fn Java_org_motlysuana_scl_core_MotlyCore_nativeInit<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    files_dir: JString<'local>,
    cache_dir: JString<'local>,
) -> jstring {
    let response = match catch_unwind(AssertUnwindSafe(|| -> Result<Value, String> {
        let f_dir = read_jstring(&mut env, &files_dir)?;
        let c_dir = read_jstring(&mut env, &cache_dir)?;
        init_core(PathBuf::from(f_dir), PathBuf::from(c_dir))
    })) {
        Ok(Ok(data)) => ok_json(data),
        Ok(Err(err)) => err_json(&err),
        Err(panic_payload) => err_json(&panic_payload_message(panic_payload)),
    };
    make_jstring(&env, &response)
}

#[no_mangle]
pub extern "system" fn Java_org_motlysuana_scl_core_MotlyCore_nativeInvoke<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    req_json: JString<'local>,
) -> jstring {
    let response = match catch_unwind(AssertUnwindSafe(|| -> Result<String, String> {
        let raw = read_jstring(&mut env, &req_json)?;
        Ok(invoke_json_str(&raw))
    })) {
        Ok(Ok(resp)) => resp,
        Ok(Err(err)) => err_json(&err),
        Err(panic_payload) => err_json(&panic_payload_message(panic_payload)),
    };
    make_jstring(&env, &response)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_track(id: u64, title: &str, artist: &str) -> Track {
        Track {
            id,
            urn: format!("soundcloud:tracks:{id}"),
            title: title.to_string(),
            artist: artist.to_string(),
            artist_id: Some(100 + id),
            artist_urn: Some(format!("soundcloud:users:{}", 100 + id)),
            artist_avatar_url: None,
            duration_ms: 210_000,
            artwork_url: Some("https://i1.sndcdn.com/artworks-test-t200x200.jpg".to_string()),
            permalink_url: Some(format!("https://soundcloud.com/test/{id}")),
            track_authorization: None,
            is_go_plus: false,
            liked: false,
        }
    }

    #[test]
    fn init_and_invoke_bootstrap_config_history_session_and_taste_dispatch() {
        let _guard = crate::config::ANDROID_PATH_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("motly_core_test_{}", std::process::id()));
        let files_dir = root.join("files");
        let cache_dir = root.join("cache");

        let init_res = init_core(files_dir.clone(), cache_dir.clone()).expect("init_core");
        assert_eq!(init_res["initialized"], true);

        // 1. Bootstrap returns clean initial state
        let boot_raw = invoke_json_str(r#"{"cmd":"bootstrap"}"#);
        let boot: Value = serde_json::from_str(&boot_raw).expect("bootstrap json");
        assert_eq!(boot["ok"], true);
        assert_eq!(boot["data"]["config"]["adblock_enabled"], true);
        assert_eq!(boot["data"]["config"]["smart_crossfade"], true);
        assert!(boot["data"]["chart_genres"].as_array().unwrap().len() >= 10);

        // 2. Partial config patch updates language + crossfade + EQ without clobbering defaults
        let save_raw = invoke_json_str(
            r#"{"cmd":"save_config","patch":{"language":"vietnamese","crossfade_secs":5.0,"low_spec":true,"prefer_hq":false}}"#,
        );
        let saved: Value = serde_json::from_str(&save_raw).expect("save_config json");
        assert_eq!(saved["ok"], true);
        assert_eq!(saved["data"]["config"]["language"], "vietnamese");
        assert_eq!(saved["data"]["config"]["low_spec"], true);
        assert_eq!(saved["data"]["config"]["prefer_hq"], false);

        // 3. Record history & listening taste + save session
        let t1 = sample_track(7001, "Tình Yêu Màu Nắng", "Đoàn Thúy Trang");
        let hist_req = json!({ "cmd": "record_history", "track": &t1 }).to_string();
        let hist_res: Value = serde_json::from_str(&invoke_json_str(&hist_req)).unwrap();
        assert_eq!(hist_res["ok"], true);
        assert_eq!(hist_res["data"]["history"].as_array().unwrap().len(), 1);

        let listen_req = json!({
            "cmd": "record_listen",
            "track": &t1,
            "listened_secs": 195.0,
            "completed": true
        })
        .to_string();
        let listen_res: Value = serde_json::from_str(&invoke_json_str(&listen_req)).unwrap();
        assert_eq!(listen_res["ok"], true);
        assert_eq!(
            listen_res["data"]["taste_summary"]["completed_tracks"],
            1
        );

        let sess_req = json!({
            "cmd": "save_session",
            "queue": [&t1],
            "queue_index": 0,
            "position_secs": 42.5,
            "shuffle": true,
            "repeat": 1
        })
        .to_string();
        let sess_res: Value = serde_json::from_str(&invoke_json_str(&sess_req)).unwrap();
        assert_eq!(sess_res["ok"], true);

        // 4. Imported playlist save & delete roundtrip
        let imp_pl = Playlist {
            id: crate::api::external_import::synthetic_imported_playlist_id(
                crate::api::external_import::ExternalPlatform::Spotify,
                "playlist:37i9dQZF1DXcBWIGoYBM5M",
            ),
            title: "Today's Top Hits".to_string(),
            creator: "Spotify".to_string(),
            creator_id: None,
            is_album: false,
            artwork_url: None,
            track_count: 1,
            tracks: vec![sample_track(7002, "Flowers", "Miley Cyrus")],
        };
        let save_imp_req =
            json!({ "cmd": "save_imported_playlist", "playlist": imp_pl }).to_string();
        let save_imp_res: Value = serde_json::from_str(&invoke_json_str(&save_imp_req)).unwrap();
        assert_eq!(save_imp_res["ok"], true);
        assert_eq!(
            save_imp_res["data"]["imported_playlists"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        let pl_tracks_req =
            json!({ "cmd": "fetch_playlist_tracks", "playlist_id": imp_pl.id }).to_string();
        let pl_tracks_res: Value = serde_json::from_str(&invoke_json_str(&pl_tracks_req)).unwrap();
        assert_eq!(pl_tracks_res["ok"], true);
        assert_eq!(
            pl_tracks_res["data"]["tracks"].as_array().unwrap()[0]["title"],
            "Flowers"
        );

        crate::library::flush_pending_writes();

        // 5. Instant 0ms cached prepare_track hit from local audio file
        let mut fake_ogg = vec![0u8; 16 * 1024];
        fake_ogg[..4].copy_from_slice(b"OggS");
        let audio_file = cache_dir.join("audio").join("track_9999.audio");
        let q_file = cache_dir.join("audio").join("track_9999.q");
        fs::write(&audio_file, &fake_ogg).unwrap();
        fs::write(&q_file, "hq256").unwrap();

        let prep_res: Value = serde_json::from_str(&invoke_json_str(
            r#"{"cmd":"prepare_track","track_id":9999,"duration_ms":180000}"#,
        ))
        .unwrap();
        assert_eq!(prep_res["ok"], true);
        assert_eq!(prep_res["data"]["cached"], true);
        assert_eq!(prep_res["data"]["quality"], "256K AAC");
        assert_eq!(prep_res["data"]["is_preview"], false);

        // 6. Malformed JSON and unknown commands never panic — always return {"ok":false,"error":...}
        let bad_json: Value = serde_json::from_str(&invoke_json_str("not-json{")).unwrap();
        assert_eq!(bad_json["ok"], false);
        let unknown_cmd: Value =
            serde_json::from_str(&invoke_json_str(r#"{"cmd":"nonexistent_cmd"}"#)).unwrap();
        assert_eq!(unknown_cmd["ok"], false);

        // Reset adblock test flags
        crate::api::adblock::apply_config(true, false);
        let _ = fs::remove_dir_all(&root);
    }
}
