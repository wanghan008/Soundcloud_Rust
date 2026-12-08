use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::i18n::Language;

const DEFAULT_VOLUME: f32 = 0.75;
const DEFAULT_CACHE_LIMIT_MB: u64 = 250;


/// Complete application color theme (separate from the album-art backdrop effect).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeStyle {
    #[default]
    OledDark,
    PureWhite,
    WarmLight,
    DeepBlue,
    Purple,
    Forest,
}
impl ThemeStyle {
    pub const ALL: [Self; 6] = [Self::OledDark, Self::PureWhite, Self::WarmLight, Self::DeepBlue, Self::Purple, Self::Forest];
    pub fn label(self, lang: Language) -> &'static str {
        match (lang, self) {
            (Language::Chinese, Self::OledDark) => "OLED 黑色",
            (Language::Chinese, Self::PureWhite) => "纯白",
            (Language::Chinese, Self::WarmLight) => "暖色护眼",
            (Language::Chinese, Self::DeepBlue) => "深蓝",
            (Language::Chinese, Self::Purple) => "紫色",
            (Language::Chinese, Self::Forest) => "森林绿",
            (Language::English, Self::OledDark) => "OLED Dark",
            (Language::English, Self::PureWhite) => "Pure White",
            (Language::English, Self::WarmLight) => "Warm Light",
            (Language::English, Self::DeepBlue) => "Deep Blue",
            (Language::English, Self::Purple) => "Purple",
            (Language::English, Self::Forest) => "Forest",
            (Language::Vietnamese, Self::OledDark) => "Đen OLED",
            (Language::Vietnamese, Self::PureWhite) => "Trắng tinh",
            (Language::Vietnamese, Self::WarmLight) => "Ánh sáng ấm",
            (Language::Vietnamese, Self::DeepBlue) => "Xanh đậm",
            (Language::Vietnamese, Self::Purple) => "Tím",
            (Language::Vietnamese, Self::Forest) => "Xanh rừng",
        }
    }
}

/// Window backdrop rendering mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackdropStyle {
    /// Animated GPU Kawarp blurred album-art shader (matches ytm-rs).
    #[default]
    Kawarp,
    /// Static blurred album-art shader (near-zero idle GPU/CPU cost).
    StaticCover,
    /// Soft multi-point radial ambient color glow.
    AmbientGlow,
    /// Minimal solid deep charcoal background.
    SolidDark,
}

impl BackdropStyle {
    pub const ALL: [Self; 4] = [
        Self::Kawarp,
        Self::StaticCover,
        Self::AmbientGlow,
        Self::SolidDark,
    ];

    pub fn label(self, lang: Language) -> &'static str {
        match (lang, self) {
            (Language::English, Self::Kawarp) => "Animated Cover Blur",
            (Language::English, Self::StaticCover) => "Static Cover Blur",
            (Language::English, Self::AmbientGlow) => "Ambient Color Glow",
            (Language::English, Self::SolidDark) => "Solid Dark",
            (Language::Vietnamese, Self::Kawarp) => "Nền chuyển động ảnh bìa",
            (Language::Vietnamese, Self::StaticCover) => "Nền ảnh bìa mờ tĩnh",
            (Language::Vietnamese, Self::AmbientGlow) => "Ánh sáng màu tỏa nhẹ",
            (Language::Vietnamese, Self::SolidDark) => "Nền tối đơn giản",
            (Language::Chinese, Self::Kawarp) => "动态封面模糊",
            (Language::Chinese, Self::StaticCover) => "静态封面模糊",
            (Language::Chinese, Self::AmbientGlow) => "环境光晕",
            (Language::Chinese, Self::SolidDark) => "纯色深色背景",
        }
    }
}

/// Accent color preference for controls, progress bar, and highlights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AccentMode {
    /// Automatically extracts a vivid accent hue from the active track's cover art.
    #[default]
    Dynamic,
    SoundCloudOrange,
    Crimson,
    Violet,
    Emerald,
    Sky,
}

impl AccentMode {
    pub const ALL: [Self; 6] = [
        Self::Dynamic,
        Self::SoundCloudOrange,
        Self::Crimson,
        Self::Violet,
        Self::Emerald,
        Self::Sky,
    ];

    pub fn label(self, lang: Language) -> &'static str {
        match (lang, self) {
            (Language::English, Self::Dynamic) => "Dynamic (Cover)",
            (Language::English, Self::SoundCloudOrange) => "SoundCloud Orange",
            (Language::English, Self::Crimson) => "Crimson",
            (Language::English, Self::Violet) => "Violet",
            (Language::English, Self::Emerald) => "Emerald",
            (Language::English, Self::Sky) => "Sky Blue",
            (Language::Vietnamese, Self::Dynamic) => "Tự động (Ảnh bìa)",
            (Language::Vietnamese, Self::SoundCloudOrange) => "Cam SoundCloud",
            (Language::Vietnamese, Self::Crimson) => "Đỏ thẫm",
            (Language::Vietnamese, Self::Violet) => "Tím",
            (Language::Vietnamese, Self::Emerald) => "Xanh ngọc",
            (Language::Vietnamese, Self::Sky) => "Xanh da trời",
            (Language::Chinese, Self::Dynamic) => "自动（封面取色）",
            (Language::Chinese, Self::SoundCloudOrange) => "SoundCloud 橙",
            (Language::Chinese, Self::Crimson) => "绯红",
            (Language::Chinese, Self::Violet) => "紫色",
            (Language::Chinese, Self::Emerald) => "翠绿",
            (Language::Chinese, Self::Sky) => "天蓝",
        }
    }

    pub fn fixed_rgb(self) -> Option<[u8; 3]> {
        match self {
            Self::Dynamic => None,
            Self::SoundCloudOrange => Some([255, 85, 0]),
            Self::Crimson => Some([239, 68, 92]),
            Self::Violet => Some([168, 85, 247]),
            Self::Emerald => Some([52, 211, 153]),
            Self::Sky => Some([56, 189, 248]),
        }
    }
}

/// 统一网络代理模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NetworkProxyMode { #[default] System, Manual, Direct }

fn default_proxy_url() -> String { "http://127.0.0.1:7897".to_string() }

fn default_true() -> bool {
    true
}

fn default_one() -> f32 {
    1.0
}

fn default_frameless() -> bool {
    cfg!(target_os = "windows")
}

/// Persistent application settings stored in `config.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub oauth_token: Option<String>,
    #[serde(default)]
    pub oauth_session_id: Option<String>,
    #[serde(default)]
    pub oauth_api_host: Option<String>,
    pub client_id: Option<String>,
    pub volume: f32,
    pub prefer_hq: bool,
    pub audio_cache_limit_mb: u64,
    #[serde(default)]
    pub network_proxy_mode: NetworkProxyMode,
    #[serde(default = "default_proxy_url")]
    pub network_proxy_url: String,

    // Audio & Equalizer
    pub output_device: Option<String>,
    #[serde(default = "default_one")]
    pub playback_speed: f32,
    pub eq_enabled: bool,
    pub eq_gains: [f32; 10],
    #[serde(default = "default_true")]
    pub eq_no_clip: bool,

    // Appearance & Language
    #[serde(default)]
    pub language: Language,
    pub backdrop_style: BackdropStyle,
    #[serde(default)]
    pub theme_style: ThemeStyle,
    #[serde(default = "default_one")]
    pub bg_brightness: f32,
    pub accent_mode: AccentMode,
    pub compact_rows: bool,
    #[serde(default = "default_frameless")]
    pub frameless_titlebar: bool,

    // Window & System
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    // [desktop-lyrics] Optional floating lyrics window (disabled by default).
    #[serde(default)]
    pub desktop_lyrics_enabled: bool,
    pub sidebar_collapsed: bool,

    // [discover] Autoplay Radio: continue with related tracks when the queue ends.
    #[serde(default = "default_true")]
    pub autoplay_radio: bool,
    // [audio] Pitch lock, loudness normalization, gapless/crossfade & custom EQ presets
    #[serde(default)]
    pub keep_pitch: bool,
    #[serde(default)]
    pub normalize_volume: bool,
    #[serde(default = "default_true")]
    pub gapless: bool,
    #[serde(default)]
    pub crossfade_secs: f32,
    #[serde(default)]
    pub eq_custom_presets: Vec<crate::audio::eq::CustomEqPreset>,
    // [smart-crossfade]
    #[serde(default = "default_true")]
    pub smart_crossfade: bool,
    // [smart-radio] Spotify-style multi-seed taste ranking for Autoplay Radio.
    #[serde(default = "default_true")]
    pub smart_radio: bool,
    // [opt-07] Low-Spec / Potato PC mode: disables multi-pass blur shadows, glass meshes & Kawarp animation.
    #[serde(default)]
    pub low_spec: bool,
    // [ytm-search] Active search source (`YtMusic` official resolver vs raw `SoundCloud`).
    #[serde(default)]
    pub search_source: crate::models::SearchSource,
    // [native-adblock] Pure-Rust HLS/API ad & promo shield + optional 30s Go+ preview filter.
    #[serde(default = "default_true")]
    pub adblock_enabled: bool,
    #[serde(default)]
    pub hide_preview_tracks: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            oauth_token: None,
            oauth_session_id: None,
            oauth_api_host: None,
            client_id: None,
            volume: DEFAULT_VOLUME,
            prefer_hq: true,
            audio_cache_limit_mb: DEFAULT_CACHE_LIMIT_MB,
            network_proxy_mode: NetworkProxyMode::System,
            network_proxy_url: default_proxy_url(),
            output_device: None,
            playback_speed: 1.0,
            eq_enabled: false,
            eq_gains: [0.0; 10],
            eq_no_clip: true,
            language: Language::default(),
            backdrop_style: BackdropStyle::Kawarp,
            theme_style: ThemeStyle::OledDark,
            bg_brightness: 1.0,
            accent_mode: AccentMode::Dynamic,
            compact_rows: false,
            frameless_titlebar: default_frameless(),
            close_to_tray: true,
            desktop_lyrics_enabled: false,
            sidebar_collapsed: false,
            autoplay_radio: true, // [discover]
            // [audio]
            keep_pitch: false,
            normalize_volume: false,
            gapless: true,
            crossfade_secs: 0.0,
            eq_custom_presets: Vec::new(),
            smart_crossfade: true, // [smart-crossfade]
            smart_radio: true, // [smart-radio]
            low_spec: false, // [opt-07]
            search_source: crate::models::SearchSource::default(), // [ytm-search]
            adblock_enabled: true, // [native-adblock]
            hide_preview_tracks: false, // [native-adblock]
        }
    }
}

/// Validates and canonicalizes a persisted OAuth gateway host against our strict allowlist
/// so `x-session-id` credentials can never be steered to an untrusted third-party host.
fn compiled_oauth_gateway_origin() -> Option<String> {
    let raw = option_env!("SOUNDCLOUD_RUST_OAUTH_GATEWAY").unwrap_or("https://motlysuana.org");
    let url = reqwest::Url::parse(raw).ok()?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(url.origin().ascii_serialization().trim_end_matches('/').to_ascii_lowercase())
}

/// Validates and canonicalizes the compiled gateway plus the legacy fallback hosts.
/// Session IDs are only sent to one of these explicitly trusted HTTPS origins.
pub fn normalize_oauth_api_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/').to_ascii_lowercase();
    if let Some(configured) = compiled_oauth_gateway_origin() {
        if trimmed == configured {
            return Some(configured);
        }
    }
    match trimmed.as_str() {
        "https://motlysuana.org" => Some("https://motlysuana.org".to_string()),
        "https://api.scdinternal.site" => Some("https://api.scdinternal.site".to_string()),
        "https://api.scnative.space" => Some("https://api.scnative.space".to_string()),
        _ => None,
    }
}

/// Smart extractor that pulls a SoundCloud `oauth_token` out of raw tokens,
/// `OAuth ...` / `Bearer ...` headers, `document.cookie`, JSON payloads, or DevTools cURL text.
pub fn extract_smart_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    // 1. Scan for canonical SoundCloud oauth_token pattern (`2-<uid>-<aid>-<secret>`) anywhere in text.
    let bytes = trimmed.as_bytes();
    for (idx, _) in trimmed.match_indices("2-") {
        if idx > 0 {
            let prev = bytes[idx - 1];
            if prev.is_ascii_alphanumeric() || prev == b'-' || prev == b'_' {
                continue;
            }
        }
        let cand: String = trimmed[idx..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .collect();
        let parts: Vec<&str> = cand.split('-').collect();
        if parts.len() >= 4
            && parts[0] == "2"
            && parts[1].chars().all(|c| c.is_ascii_digit())
            && parts[2].chars().all(|c| c.is_ascii_digit())
            && parts[3].len() >= 6
        {
            return Some(cand);
        }
    }

    // 2. Key-value cookie/JSON extraction (`oauth_token=...` or `"oauth_token":"..."`).
    for key in ["oauth_token=", "oauth_token\":", "access_token\":"] {
        if let Some(pos) = trimmed.find(key) {
            let rest = trimmed[pos + key.len()..]
                .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ':' | '='));
            let val: String = rest
                .chars()
                .take_while(|c| !c.is_whitespace() && !matches!(c, ';' | '"' | '\'' | ',' | '}'))
                .collect();
            if let Some(tok) = normalize_oauth_token(&val) {
                return Some(tok);
            }
        }
    }

    normalize_oauth_token(trimmed)
}

/// Normalizes a pasted SoundCloud `oauth_token` by trimming whitespace and
/// stripping an optional `OAuth` or `Bearer` scheme prefix.
pub fn normalize_oauth_token(raw: &str) -> Option<String> {
    let mut cleaned = raw.trim().trim_matches('"').trim_matches('\'').trim();
    for prefix in ["OAuth", "oauth", "Bearer", "bearer"] {
        if let Some(rest) = cleaned.strip_prefix(prefix) {
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                cleaned = rest.trim();
                break;
            }
        }
    }
    let cleaned = cleaned.trim_matches('"').trim_matches('\'').trim();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned.to_string())
    }
}

static WRITE_PROBE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Verifies that `dir` can be created and actually written to (catching read-only `Program Files`,
/// write-protected USB sticks, and locked cybercafe shares where directory metadata bits lie).
pub fn probe_dir_writable(dir: &Path) -> bool {
    if dir.as_os_str().is_empty() {
        return false;
    }
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let seq = WRITE_PROBE_SEQ.fetch_add(1, Ordering::Relaxed);
    let probe = dir.join(format!(
        ".motly_write_probe_{}_{}.tmp",
        std::process::id(),
        seq
    ));
    let ok = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .and_then(|mut f| {
            f.write_all(b"ok")?;
            f.flush()
        })
        .is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

/// Selects a writable audio cache directory: `preferred` if writable, else `proj_cache_root/audio`
/// if writable, else `%TEMP%/MotlySCL/audio`.
pub fn resolve_writable_cache_dir_with(
    preferred: &Path,
    proj_cache_root: Option<&Path>,
    temp_root: &Path,
) -> PathBuf {
    if probe_dir_writable(preferred) {
        return preferred.to_path_buf();
    }
    if let Some(root) = proj_cache_root {
        let cand = root.join("audio");
        if cand != preferred && probe_dir_writable(&cand) {
            return cand;
        }
    }
    let fallback = temp_root.join("MotlySCL").join("audio");
    let _ = fs::create_dir_all(&fallback);
    fallback
}

fn resolve_app_paths_with(
    exe_dir: Option<&Path>,
    proj_dirs: Option<(&Path, &Path)>,
    temp_root: &Path,
) -> (PathBuf, PathBuf) {
    let proj_cfg_root = proj_dirs.map(|(cfg, _)| cfg);
    let proj_cache_root = proj_dirs.map(|(_, cache)| cache);

    if let Some(dir) = exe_dir {
        let portable_cfg = dir.join("config.json");
        if portable_cfg.exists() {
            let portable_cache = dir.join("cache").join("audio");
            let cache_dir =
                resolve_writable_cache_dir_with(&portable_cache, proj_cache_root, temp_root);
            let cfg_path = if probe_dir_writable(dir) {
                portable_cfg
            } else {
                let writable_cfg_dir = proj_cfg_root
                    .filter(|p| probe_dir_writable(p))
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| {
                        let t = temp_root.join("MotlySCL");
                        let _ = fs::create_dir_all(&t);
                        t
                    });
                let target_cfg = writable_cfg_dir.join("config.json");
                if !target_cfg.exists() {
                    let _ = fs::copy(&portable_cfg, &target_cfg);
                }
                target_cfg
            };
            return (cfg_path, cache_dir);
        }
    }

    if let Some((cfg_root, cache_root)) = proj_dirs {
        let cfg_path = if probe_dir_writable(cfg_root) {
            cfg_root.join("config.json")
        } else {
            let t = temp_root.join("MotlySCL");
            let _ = fs::create_dir_all(&t);
            t.join("config.json")
        };
        let proj_cache = cache_root.join("audio");
        let cache_dir = resolve_writable_cache_dir_with(&proj_cache, None, temp_root);
        return (cfg_path, cache_dir);
    }

    let fallback_root = temp_root.join("MotlySCL");
    let _ = fs::create_dir_all(fallback_root.join("audio"));
    (PathBuf::from("config.json"), fallback_root.join("audio"))
}

/// Resolves the config file path and audio cache directory.
/// Supports portable mode when `config.json` already exists beside the executable,
/// falling back to `ProjectDirs` or `%TEMP%\MotlySCL\audio` when the candidate directory is read-only.
pub fn resolve_app_paths() -> (PathBuf, PathBuf) {
    let exe_path = std::env::current_exe().ok();
    let exe_dir = exe_path.as_deref().and_then(Path::parent);
    let proj = ProjectDirs::from("com", "MotlySCL", "MotlySCL");
    let proj_refs = proj.as_ref().map(|p| (p.config_dir(), p.cache_dir()));
    let temp_root = std::env::temp_dir();
    resolve_app_paths_with(exe_dir, proj_refs, &temp_root)
}

fn unprotect_optional_secret<F>(
    raw: Option<String>,
    normalize: F,
    needs_migration: &mut bool,
) -> Option<String>
where
    F: FnOnce(&str) -> Option<String>,
{
    let raw = raw?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if crate::platform::secrets::is_protected_secret(trimmed) {
        let Ok(plain) = crate::platform::secrets::unprotect_secret(trimmed) else {
            return None;
        };
        normalize(&plain)
    } else {
        let normalized = normalize(trimmed)?;
        if cfg!(target_os = "windows") {
            *needs_migration = true;
        }
        Some(normalized)
    }
}

fn protect_optional_secret(val: &mut Option<String>) -> Result<(), String> {
    if let Some(plain) = val.as_deref() {
        if !plain.is_empty() {
            *val = Some(crate::platform::secrets::protect_secret(plain)?);
        }
    }
    Ok(())
}

impl AppConfig {
    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut cfg: Self = serde_json::from_str(&raw).unwrap_or_default();
        let mut needs_dpapi_migration = false;
        cfg.oauth_token = unprotect_optional_secret(
            cfg.oauth_token.take(),
            normalize_oauth_token,
            &mut needs_dpapi_migration,
        );
        cfg.oauth_session_id = unprotect_optional_secret(
            cfg.oauth_session_id.take(),
            |s| {
                let s = s.trim();
                if s.is_empty() || s == "undefined" || s == "null" {
                    None
                } else {
                    Some(s.to_string())
                }
            },
            &mut needs_dpapi_migration,
        );
        cfg.oauth_api_host = cfg
            .oauth_api_host
            .as_deref()
            .and_then(normalize_oauth_api_host);
        cfg.volume = cfg.volume.clamp(0.0, 1.0);
        cfg.playback_speed = cfg.playback_speed.clamp(0.5, 2.0);
        cfg.bg_brightness = cfg.bg_brightness.clamp(0.4, 1.6);
        for g in &mut cfg.eq_gains {
            *g = if g.is_finite() { g.clamp(-12.0, 12.0) } else { 0.0 };
        }
        // [audio] sanitize DSP & custom EQ presets
        cfg.crossfade_secs = if cfg.crossfade_secs.is_finite() {
            cfg.crossfade_secs.clamp(0.0, crate::audio::dsp::MAX_CROSSFADE_SECS)
        } else {
            0.0
        };
        let mut clean_presets = Vec::with_capacity(
            cfg.eq_custom_presets
                .len()
                .min(crate::audio::eq::MAX_CUSTOM_PRESETS),
        );
        for p in std::mem::take(&mut cfg.eq_custom_presets) {
            let _ = crate::audio::eq::save_custom_preset(&mut clean_presets, &p.name, &p.gains);
        }
        cfg.eq_custom_presets = clean_presets;
        if needs_dpapi_migration {
            let _ = cfg.save_to(path);
        }
        // [native-adblock]
        crate::api::adblock::apply_config(cfg.adblock_enabled, cfg.hide_preview_tracks);
        cfg
    }

    /// Writes configuration atomically via `.tmp` + rename so crashes never corrupt state.
    /// Sensitive credentials are protected via Windows DPAPI on a cloned payload so in-memory
    /// tokens remain usable for the active session.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create config directory: {e}"))?;
            }
        }
        let mut persisted = self.clone();
        protect_optional_secret(&mut persisted.oauth_token)?;
        protect_optional_secret(&mut persisted.oauth_session_id)?;

        let json = serde_json::to_vec_pretty(&persisted)
            .map_err(|e| format!("Failed to serialize config: {e}"))?;

        let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        fs::write(&tmp, json).map_err(|e| format!("Failed to write temp config: {e}"))?;
        if let Err(err) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(path);
            if let Err(retry_err) = fs::rename(&tmp, path) {
                let _ = fs::remove_file(&tmp);
                return Err(format!("Failed to commit config: {err}; {retry_err}"));
            }
        }
        Ok(())
    }

    /// Enqueues an off-thread coalesced `config.json` save on `motly-persist`.
    /// Clones `self` cheaply on the UI thread while Windows DPAPI `CryptProtectData`,
    /// pretty JSON serialization, and atomic `.tmp` + rename run on the background worker.
    #[allow(dead_code)]
    pub fn save_to_background(&self, path: PathBuf) {
        if path.as_os_str().is_empty() {
            return;
        }
        let mut persisted = self.clone();
        crate::library::enqueue_write_deferred(path, move || {
            protect_optional_secret(&mut persisted.oauth_token).ok()?;
            protect_optional_secret(&mut persisted.oauth_session_id).ok()?;
            serde_json::to_vec_pretty(&persisted).ok()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn normalize_oauth_token_handles_prefixes_quotes_and_whitespace() {
        assert_eq!(normalize_oauth_token("   "), None);
        assert_eq!(normalize_oauth_token("OAuth  "), None);
        assert_eq!(
            normalize_oauth_token("  OAuth 2-12345-67890-abcdef  "),
            Some("2-12345-67890-abcdef".to_string())
        );
        assert_eq!(
            normalize_oauth_token("Bearer \"2-999-abc\""),
            Some("2-999-abc".to_string())
        );
        assert_eq!(
            normalize_oauth_token("2-raw-token"),
            Some("2-raw-token".to_string())
        );
    }

    #[test]
    fn extract_smart_token_parses_cookies_curl_and_json() {
        assert_eq!(
            extract_smart_token("sc_session=abc; oauth_token=2-298612-123456-AbCdEfGh; theme=dark")
                .as_deref(),
            Some("2-298612-123456-AbCdEfGh")
        );
        assert_eq!(
            extract_smart_token(r#"curl -H "Authorization: OAuth 2-111-222-Xyz12345" https://api-v2.soundcloud.com"#)
                .as_deref(),
            Some("2-111-222-Xyz12345")
        );
        assert_eq!(
            extract_smart_token(r#"{"oauth_token": "2-999-888-TokEn999"}"#).as_deref(),
            Some("2-999-888-TokEn999")
        );
    }

    #[test]
    fn config_roundtrip_save_and_load_atomic() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("motly_cfg_{}_{}", std::process::id(), seq));
        let path = dir.join("config.json");

        let cfg = AppConfig {
            oauth_token: Some("2-test-token".to_string()),
            client_id: Some("cid123".to_string()),
            volume: 0.42,
            prefer_hq: true,
            audio_cache_limit_mb: 300,
            playback_speed: 1.25,
            eq_enabled: true,
            eq_gains: [4.0, 3.0, 1.0, 0.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0],
            backdrop_style: BackdropStyle::StaticCover,
            accent_mode: AccentMode::Violet,
            close_to_tray: false,
            ..AppConfig::default()
        };
        cfg.save_to(&path).expect("save_to must succeed");

        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.oauth_token.as_deref(), Some("2-test-token"));
        assert_eq!(loaded.client_id.as_deref(), Some("cid123"));
        assert!((loaded.volume - 0.42).abs() < 1e-5);
        assert!((loaded.playback_speed - 1.25).abs() < 1e-5);
        assert!(loaded.eq_enabled);
        assert_eq!(loaded.eq_gains[0], 4.0);
        assert_eq!(loaded.backdrop_style, BackdropStyle::StaticCover);
        assert_eq!(loaded.accent_mode, AccentMode::Violet);
        assert!(!loaded.close_to_tray);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_v1_config_deserializes_with_safe_defaults() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("motly_cfg_old_{}_{}", std::process::id(), seq));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        fs::write(
            &path,
            r#"{"oauth_token":"2-legacy","volume":0.8,"prefer_hq":true,"audio_cache_limit_mb":250}"#,
        )
        .unwrap();

        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.oauth_token.as_deref(), Some("2-legacy"));
        assert_eq!(loaded.playback_speed, 1.0);
        assert!(loaded.close_to_tray);
        assert!(loaded.eq_no_clip);
        assert_eq!(loaded.backdrop_style, BackdropStyle::Kawarp);
        assert_eq!(loaded.language, Language::Chinese);
        assert_eq!(loaded.oauth_api_host, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalize_oauth_api_host_allows_only_known_gateways() {
        let compiled = option_env!("SOUNDCLOUD_RUST_OAUTH_GATEWAY").unwrap_or("https://motlysuana.org");
        assert_eq!(
            normalize_oauth_api_host(compiled).as_deref(),
            Some(compiled.trim_end_matches('/'))
        );
        assert_eq!(
            normalize_oauth_api_host("  https://motlysuana.org/  ").as_deref(),
            Some("https://motlysuana.org")
        );
        assert_eq!(
            normalize_oauth_api_host("HTTPS://API.SCDINTERNAL.SITE/").as_deref(),
            Some("https://api.scdinternal.site")
        );
        assert_eq!(
            normalize_oauth_api_host("https://api.scnative.space").as_deref(),
            Some("https://api.scnative.space")
        );
        assert_eq!(normalize_oauth_api_host("http://motlysuana.org"), None);
        assert_eq!(normalize_oauth_api_host("https://evil.example.com"), None);
    }

    #[test]
    fn config_persists_language_and_oauth_api_host_atomically() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("motly_cfg_i18n_{}_{}", std::process::id(), seq));
        let path = dir.join("config.json");

        let cfg = AppConfig {
            oauth_session_id: Some("sid_motly_1".to_string()),
            oauth_api_host: Some("https://motlysuana.org".to_string()),
            language: Language::Vietnamese,
            ..AppConfig::default()
        };
        cfg.save_to(&path).expect("save_to must succeed");

        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.oauth_session_id.as_deref(), Some("sid_motly_1"));
        assert_eq!(loaded.oauth_api_host.as_deref(), Some("https://motlysuana.org"));
        assert_eq!(loaded.language, Language::Vietnamese);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_v16_plaintext_and_corrupted_dpapi_tokens_load_gracefully() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("motly_cfg_dpapi_{}_{}", std::process::id(), seq));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");

        // Legacy v1.6.0 config with plaintext credentials and removed enable_drm_fallback flag
        fs::write(
            &path,
            r#"{"oauth_token":"OAuth 2-v16-plain","oauth_session_id":"sid_v16","enable_drm_fallback":true}"#,
        )
        .unwrap();
        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.oauth_token.as_deref(), Some("2-v16-plain"));
        assert_eq!(loaded.oauth_session_id.as_deref(), Some("sid_v16"));

        // Corrupted or non-decryptable DPAPI token falls back to signed-out rather than failing
        fs::write(
            &path,
            r#"{"oauth_token":"dpapi:v1:!!!","oauth_session_id":"dpapi:v1:bad"}"#,
        )
        .unwrap();
        let recovered = AppConfig::load_from(&path);
        assert_eq!(recovered.oauth_token, None);
        assert_eq!(recovered.oauth_session_id, None);

        let _ = fs::remove_dir_all(&dir);
    }

    // [audio]
    #[test]
    fn audio_dsp_and_custom_presets_roundtrip_and_clamp() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("motly_cfg_audio_{}_{}", std::process::id(), seq));
        let path = dir.join("config.json");

        let cfg = AppConfig {
            keep_pitch: true,
            normalize_volume: true,
            gapless: false,
            crossfade_secs: 99.0,
            eq_custom_presets: vec![crate::audio::eq::CustomEqPreset {
                name: "  Bass  Room ".to_string(),
                gains: [6.0, 4.0, 2.0, 0.0, -1.0, 0.0, 1.0, 2.0, 3.0, 40.0],
            }],
            ..AppConfig::default()
        };
        cfg.save_to(&path).expect("save_to must succeed");

        let loaded = AppConfig::load_from(&path);
        assert!(loaded.keep_pitch);
        assert!(loaded.normalize_volume);
        assert!(!loaded.gapless);
        assert!((loaded.crossfade_secs - crate::audio::dsp::MAX_CROSSFADE_SECS).abs() < 1e-5);
        assert_eq!(loaded.eq_custom_presets.len(), 1);
        assert_eq!(loaded.eq_custom_presets[0].name, "Bass Room");
        assert_eq!(loaded.eq_custom_presets[0].gains[9], 12.0);

        let _ = fs::remove_dir_all(&dir);
    }

    // [smart-crossfade]
    #[test]
    fn smart_crossfade_defaults_true_and_roundtrips() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("motly_cfg_sxf_{}_{}", std::process::id(), seq));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");

        // Legacy config without `smart_crossfade` defaults to true.
        fs::write(&path, r#"{"volume":0.75}"#).unwrap();
        let legacy = AppConfig::load_from(&path);
        assert!(legacy.smart_crossfade);

        let cfg = AppConfig {
            smart_crossfade: false,
            crossfade_secs: 5.0,
            ..AppConfig::default()
        };
        cfg.save_to(&path).expect("save_to must succeed");
        let loaded = AppConfig::load_from(&path);
        assert!(!loaded.smart_crossfade);
        assert!((loaded.crossfade_secs - 5.0).abs() < 1e-5);

        let _ = fs::remove_dir_all(&dir);
    }

    // [smart-radio]
    #[test]
    fn smart_radio_defaults_true_and_roundtrips() {
        assert!(AppConfig::default().smart_radio);
        let legacy: AppConfig =
            serde_json::from_str(r#"{"volume":0.6,"autoplay_radio":true}"#).expect("legacy");
        assert!(legacy.smart_radio);
        let disabled: AppConfig =
            serde_json::from_str(r#"{"smart_radio":false}"#).expect("disabled");
        assert!(!disabled.smart_radio);
    }

    #[test]
    fn save_to_background_coalesces_and_protects_secrets_off_thread() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("motly_cfg_bg_{}_{}", std::process::id(), seq));
        let path = dir.join("config.json");

        for step in 1..=5 {
            let cfg = AppConfig {
                oauth_token: Some("2-bg-token-secret".to_string()),
                oauth_session_id: Some("sid_bg_secret".to_string()),
                volume: (step as f32) * 0.15,
                ..AppConfig::default()
            };
            cfg.save_to_background(path.clone());
        }
        crate::library::flush_pending_writes();

        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.oauth_token.as_deref(), Some("2-bg-token-secret"));
        assert_eq!(loaded.oauth_session_id.as_deref(), Some("sid_bg_secret"));
        assert!((loaded.volume - 0.75).abs() < 1e-5);

        let _ = fs::remove_dir_all(&dir);
    }

    // [opt-07]
    #[test]
    fn low_spec_defaults_false_and_roundtrips() {
        assert!(!AppConfig::default().low_spec);
        let legacy: AppConfig = serde_json::from_str(r#"{"volume":0.75}"#).expect("legacy");
        assert!(!legacy.low_spec);

        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("motly_cfg_lowspec_{}_{}", std::process::id(), seq));
        let path = dir.join("config.json");
        let cfg = AppConfig {
            low_spec: true,
            ..AppConfig::default()
        };
        cfg.save_to(&path).expect("save_to must succeed");
        let loaded = AppConfig::load_from(&path);
        assert!(loaded.low_spec);
        let _ = fs::remove_dir_all(&dir);
    }

    // [ytm-search]
    #[test]
    fn search_source_defaults_to_ytmusic_and_roundtrips() {
        assert_eq!(
            AppConfig::default().search_source,
            crate::models::SearchSource::YtMusic
        );
        let legacy: AppConfig = serde_json::from_str(r#"{"volume":0.75}"#).expect("legacy");
        assert_eq!(legacy.search_source, crate::models::SearchSource::YtMusic);

        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("motly_cfg_ytmsrc_{}_{}", std::process::id(), seq));
        let path = dir.join("config.json");
        let cfg = AppConfig {
            search_source: crate::models::SearchSource::SoundCloud,
            ..AppConfig::default()
        };
        cfg.save_to(&path).expect("save_to must succeed");
        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.search_source, crate::models::SearchSource::SoundCloud);
        let _ = fs::remove_dir_all(&dir);
    }

    // [native-adblock]
    #[test]
    fn native_adblock_config_defaults_roundtrips_and_syncs_atomics() {
        let def = AppConfig::default();
        assert!(def.adblock_enabled);
        assert!(!def.hide_preview_tracks);

        let legacy: AppConfig = serde_json::from_str(r#"{"volume":0.75}"#).expect("legacy");
        assert!(legacy.adblock_enabled);
        assert!(!legacy.hide_preview_tracks);

        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "motly_cfg_adblock_{}_{}",
            std::process::id(),
            seq
        ));
        let path = dir.join("config.json");

        let cfg = AppConfig {
            adblock_enabled: false,
            hide_preview_tracks: true,
            ..AppConfig::default()
        };
        cfg.save_to(&path).expect("save_to must succeed");

        let loaded = AppConfig::load_from(&path);
        assert!(!loaded.adblock_enabled);
        assert!(loaded.hide_preview_tracks);
        assert!(!crate::api::adblock::is_enabled());
        assert!(crate::api::adblock::hide_previews_enabled());

        crate::api::adblock::apply_config(true, false);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_app_paths_and_probe_dir_writable_fallback_on_readonly_dirs() {
        assert!(!probe_dir_writable(Path::new("")));

        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "motly_cfg_ro_paths_{}_{}",
            std::process::id(),
            seq
        ));
        let writable_exe = root.join("portable_rw");
        let blocked_exe = root.join("portable_blocked");
        let proj_cfg = root.join("appdata_cfg");
        let proj_cache = root.join("appdata_cache");
        let temp_fb = root.join("temp_fb");
        fs::create_dir_all(&writable_exe).unwrap();
        fs::create_dir_all(&blocked_exe).unwrap();

        // 1. Writable portable directory uses exe_dir/config.json + exe_dir/cache/audio cleanly.
        fs::write(writable_exe.join("config.json"), r#"{"volume":0.55}"#).unwrap();
        let (cfg1, cache1) = resolve_app_paths_with(
            Some(&writable_exe),
            Some((&proj_cfg, &proj_cache)),
            &temp_fb,
        );
        assert_eq!(cfg1, writable_exe.join("config.json"));
        assert_eq!(cache1, writable_exe.join("cache").join("audio"));
        assert!(probe_dir_writable(&cache1));

        // 2. Portable directory whose cache path cannot be created/written falls back to ProjectDirs cache.
        fs::write(blocked_exe.join("config.json"), r#"{"volume":0.33}"#).unwrap();
        // A regular file at `blocked_exe/cache` guarantees `create_dir_all(cache/audio)` fails on all OSes.
        fs::write(blocked_exe.join("cache"), b"readonly_blocker").unwrap();
        assert!(!probe_dir_writable(&blocked_exe.join("cache").join("audio")));

        let (_, cache2) = resolve_app_paths_with(
            Some(&blocked_exe),
            Some((&proj_cfg, &proj_cache)),
            &temp_fb,
        );
        assert_eq!(cache2, proj_cache.join("audio"));
        assert!(probe_dir_writable(&cache2));

        // 3. When ProjectDirs cache is also unwritable, falls back to temp_root/MotlySCL/audio.
        let blocked_proj_cache = root.join("proj_cache_file_blocker");
        fs::write(&blocked_proj_cache, b"readonly_proj_cache").unwrap();
        let (_, cache3) = resolve_app_paths_with(
            Some(&blocked_exe),
            Some((&proj_cfg, &blocked_proj_cache)),
            &temp_fb,
        );
        assert_eq!(cache3, temp_fb.join("MotlySCL").join("audio"));
        assert!(probe_dir_writable(&cache3));

        // 4. On Unix (non-root), verify chmod 0o555 read-only portable directory copies config & falls back.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ro_exe = root.join("portable_chmod_555");
            fs::create_dir_all(&ro_exe).unwrap();
            fs::write(ro_exe.join("config.json"), r#"{"volume":0.25}"#).unwrap();
            fs::set_permissions(&ro_exe, fs::Permissions::from_mode(0o555)).unwrap();
            if !probe_dir_writable(&ro_exe) {
                let ro_proj_cfg = root.join("ro_appdata_cfg");
                let ro_proj_cache = root.join("ro_appdata_cache");
                let (cfg_ro, cache_ro) = resolve_app_paths_with(
                    Some(&ro_exe),
                    Some((&ro_proj_cfg, &ro_proj_cache)),
                    &temp_fb,
                );
                assert_eq!(cfg_ro, ro_proj_cfg.join("config.json"));
                assert_eq!(cache_ro, ro_proj_cache.join("audio"));
                assert!(cfg_ro.exists(), "portable seed config.json should be copied");
            }
            let _ = fs::set_permissions(&ro_exe, fs::Permissions::from_mode(0o755));
        }

        let _ = fs::remove_dir_all(&root);
    }
}
