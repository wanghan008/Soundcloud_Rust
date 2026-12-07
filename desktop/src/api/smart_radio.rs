//! [smart-radio] Spotify-style Local Hybrid Recommendation & Smart Radio Engine.
//!
//! Pure native Rust (zero extra crates, `< 40 KB` bounded `taste.json`):
//! 1. **Implicit + Explicit Behavioral Taste Engine (`TasteProfile`)**:
//!    - Fast Skip (`< 20s` on tracks `>= 45s`): negative artist/track delta (`-1.4`), skip count
//!      and exponential cooldown window (`last_skipped_unix`).
//!    - Partial Listen (`>= 20s` and `< 70%` duration): mild positive delta (`+0.35`).
//!    - Full Completion (`>= 70%` duration or natural `AudioEnded` / `AutoAdvanced`): strong
//!      positive boost (`+1.6`) to `artist_affinity` and track `seed_score`.
//!    - Explicit Like / Unlike: `+2.5` on like (clearing skip cooldown), `-2.0` on unlike.
//!    - Smooth 21-day exponential half-life decay toward neutral (`0.0`) so evolving taste stays fresh.
//! 2. **Multi-Seed Fan-Out (`select_radio_seeds`, `SoundCloudClient::fetch_smart_radio_tracks`)**:
//!    - Selects up to 4 diverse seeds: primary anchor (`1.0`), 1–2 recent completed/liked session
//!      tracks (`0.75`), and a top-affinity track from a different artist (`0.60`).
//!    - Concurrent `/tracks/{id}/related` fan-out via `futures_util::future::join_all` with
//!      graceful partial-failure tolerance and single-seed cold-start fallback.
//! 3. **3-Pillar Hybrid Re-Ranker + 80/20 Exploration + Artist Spacing**:
//!    - Collaborative co-occurrence bonus when 2+ seeds recommend the same candidate track.
//!    - Personal artist/track/token taste bonus, skip-cooldown & recent-play filtering, and
//!      Go+ `PREVIEW 30S` deprioritization behind full playable streams.
//!    - Session duration / vibe coherence against the median of the last 3–5 completed tracks.
//!    - ~80% highest-score exploitation + ~20% high-co-occurrence unheard discovery artists
//!      (`play_count == 0`), interleaved so the same artist never plays back-to-back.

use std::collections::{HashMap, HashSet, VecDeque};
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use futures_util::future::join_all;
use lru::LruCache;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::api::ytmusic::{
    global_resolve_semaphore, is_ytm_in_backoff, requested_derivative_mask, trip_ytm_backoff,
    unified_canonical_cache_key, unified_track_cache_get, unified_track_cache_put,
    CANONICAL_CACHE_CAPACITY, DERIVATIVE_MASK_ANY, YTM_ORIGIN,
};
use crate::api::SoundCloudClient;
use crate::i18n::Language;
use crate::library::history::History;
use crate::library::write_atomic;
use crate::models::Track;

/// Maximum persisted artist entries in `taste.json`.
pub const MAX_ARTIST_STATS: usize = 300;
/// Maximum persisted per-track stat entries in `taste.json`.
pub const MAX_TRACK_STATS: usize = 500;
/// Maximum persisted title/vibe keyword weights in `taste.json`.
pub const MAX_TOKEN_STATS: usize = 80;
/// Hard ceiling on serialized `taste.json` bytes (`< 40 KB`).
pub const MAX_TASTE_JSON_BYTES: usize = 39 * 1024;

/// Maximum concurrent `/tracks/{id}/related` seed requests per Smart Radio refill.
pub const MAX_RADIO_SEEDS: usize = 4;
/// Related candidates requested per seed during multi-seed fan-out.
pub const PER_SEED_FETCH_LIMIT: usize = 25;
/// Target batch size returned by Smart Radio (~15–20 tracks).
pub const DEFAULT_SMART_BATCH_SIZE: usize = 18;

/// Heavy score penalty applied to cover / karaoke / nhạc sống / beat / ringtone / derivative
/// candidates whenever the primary seed track itself is an original song.
pub const COVER_DERIVATIVE_PENALTY: f32 = -4.5;
/// Number of recent session/history tracks whose canonical song signatures are excluded.
pub const MAX_EXCLUDED_HISTORY_SIGNATURES: usize = 25;

/// Crisp HTTP timeout for YouTube Music InnerTube Automix requests so offline mode never stalls.
pub const YTM_AUTOMIX_TIMEOUT_SECS: u64 = 5;
/// Hard outer wall-clock ceiling (`4.5s`) for the entire Smart Radio YT Music Automix pipeline.
pub const YTM_AUTOMIX_OUTER_TIMEOUT: Duration = Duration::from_millis(4_500);
/// Maximum diverse YouTube Music Automix recommendations parsed per radio seed.
pub const YTM_AUTOMIX_PARSE_LIMIT: usize = 12;
/// Maximum distinct official Automix songs resolved to playable SoundCloud `Track`s per refill.
pub const YTM_AUTOMIX_RESOLVE_LIMIT: usize = 8;
/// Bounded concurrency when resolving Automix songs on SoundCloud.
#[allow(dead_code)]
pub const YTM_RESOLVE_CONCURRENCY: usize = 4;
/// Capacity of the shared `LruCache<String, Track>` (`ytmusic::CANONICAL_CACHE_CAPACITY` = `320`).
#[allow(dead_code)]
pub const YTM_RESOLVE_CACHE_CAP: usize = CANONICAL_CACHE_CAPACITY;
/// Capacity of the in-memory `LruCache` caching raw Automix tracklists by canonical seed key.
const YTM_SEED_LIST_CACHE_CAP: usize = 32;
/// Maximum raw Automix panel items retained per seed to keep per-seed Vec memory slim.
const MAX_RAW_YTM_PANEL_ITEMS: usize = 24;

const YTM_SEARCH_URL: &str = "https://music.youtube.com/youtubei/v1/search?prettyPrint=false";
const YTM_NEXT_URL: &str = "https://music.youtube.com/youtubei/v1/next?prettyPrint=false";
const YTM_CLIENT_NAME: &str = "WEB_REMIX";
const YTM_CLIENT_VERSION: &str = "1.20250101.01.00";

/// Listening under 20 seconds on a track `>= 45s` is treated as a Fast Skip.
pub const FAST_SKIP_THRESHOLD_SECS: f64 = 20.0;
/// Short intros/interludes under 45 seconds are exempt from fast-skip penalties.
pub const FAST_SKIP_MIN_DURATION_MS: u64 = 45_000;
/// Listening to `>= 70%` of a track counts as a Full Completion even on manual advance.
pub const COMPLETION_RATIO_THRESHOLD: f64 = 0.70;

/// Smooth exponential decay half-life (21 days in seconds).
const HALF_LIFE_SECS: f64 = 21.0 * 86_400.0;
/// Base cooldown for a track after 1 fast skip (6 hours; scales up on repeated skips).
pub const SKIP_COOLDOWN_BASE_SECS: u64 = 6 * 3600;
/// Window during which recently played tracks are suppressed from radio refills (2 hours).
pub const RECENT_PLAY_WINDOW_SECS: u64 = 2 * 3600;

// Behavioral delta weights
const DELTA_FAST_SKIP_ARTIST: f32 = -1.4;
const DELTA_FAST_SKIP_TRACK: f32 = -1.8;
const DELTA_FAST_SKIP_TOKEN: f32 = -0.25;
const DELTA_PARTIAL_ARTIST: f32 = 0.35;
const DELTA_PARTIAL_TRACK: f32 = 0.35;
const DELTA_COMPLETION_ARTIST: f32 = 1.6;
const DELTA_COMPLETION_TRACK: f32 = 1.6;
const DELTA_COMPLETION_TOKEN: f32 = 0.30;
const DELTA_LIKE: f32 = 2.5;
const DELTA_UNLIKE: f32 = -2.0;

const MIN_ARTIST_AFFINITY: f32 = -8.0;
const MAX_ARTIST_AFFINITY: f32 = 12.0;
const MIN_TRACK_SCORE: f32 = -6.0;
const MAX_TRACK_SCORE: f32 = 12.0;
const MIN_TOKEN_WEIGHT: f32 = -3.0;
const MAX_TOKEN_WEIGHT: f32 = 4.5;

/// Synthetic high-bit flag for deterministic artist-name hashes when `track.artist_id` is `None`.
const SYNTHETIC_ARTIST_BIT: u64 = 1u64 << 63;

/// Common non-informative stopwords excluded when learning vibe tokens from track titles.
const TITLE_STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "from", "feat", "ft", "prod", "official", "audio", "video",
    "music", "track", "song", "original", "version", "edit", "mix", "free", "download", "out",
    "now", "new", "part", "vol", "you", "your", "this", "that", "nhac", "bai", "hat", "cua",
];

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn round2(v: f32) -> f32 {
    if !v.is_finite() {
        0.0
    } else {
        (v * 100.0).round() / 100.0
    }
}

fn decay_factor(updated_at: u64, now_unix: u64) -> f32 {
    if updated_at == 0 || now_unix <= updated_at {
        return 1.0;
    }
    let elapsed = (now_unix - updated_at) as f64;
    0.5_f64.powf(elapsed / HALF_LIFE_SECS) as f32
}

/// Computes a stable `u64` artist key: uses SoundCloud's `artist_id` when present, or a
/// deterministic FNV-1a hash of the normalized artist name (with bit 63 set) otherwise.
pub fn effective_artist_key(track: &Track) -> Option<u64> {
    if let Some(id) = track.artist_id.filter(|&id| id > 0 && (id & SYNTHETIC_ARTIST_BIT) == 0) {
        return Some(id);
    }
    let trimmed = track.artist.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("unknown artist") {
        return None;
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for ch in trimmed.chars().flat_map(char::to_lowercase) {
        let mut buf = [0u8; 4];
        for &b in ch.encode_utf8(&mut buf).as_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    Some(hash | SYNTHETIC_ARTIST_BIT)
}

/// Extracts up to 4 normalized vibe/genre tokens from a track title (e.g. `lofi`, `phonk`, `house`).
pub fn extract_vibe_tokens(title: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in title.split(|c: char| !c.is_alphanumeric()) {
        if raw.chars().count() < 3 || raw.chars().count() > 16 {
            continue;
        }
        if raw.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let low: String = raw.chars().flat_map(char::to_lowercase).collect();
        if TITLE_STOPWORDS.contains(&low.as_str()) || out.contains(&low) {
            continue;
        }
        out.push(low);
        if out.len() >= 4 {
            break;
        }
    }
    out
}

const STRONG_VERSION_TOKENS: &[&str] = &[
    "cover",
    "acoustic",
    "remix",
    "bootleg",
    "mashup",
    "karaoke",
    "instrumental",
    "inst",
    "lofi",
    "slowed",
    "reverb",
    "nightcore",
    "8d",
    "official",
    "mv",
    "lyrics",
    "lyric",
    "hd",
    "hq",
    "4k",
    "ver",
    "version",
    "ost",
    "ringtone",
    "parody",
    "remake",
    "rework",
    "remaster",
    "remastered",
    "vinahouse",
    "visualizer",
    "vietsub",
    "engsub",
];

const BRACKET_EXTRA_TOKENS: &[&str] = &[
    "ft",
    "feat",
    "featuring",
    "prod",
    "produced",
    "with",
    "by",
    "x",
    "beat",
    "live",
    "video",
    "audio",
    "full",
    "edit",
    "mix",
    "vip",
    "extended",
    "radio",
    "piano",
    "guitar",
    "violin",
    "sax",
    "organ",
    "ukulele",
    "band",
    "session",
    "unplugged",
    "demo",
    "free",
    "download",
    "dl",
];

const ARTIST_CHANNEL_NOISE: &[&str] = &[
    "official",
    "music",
    "channel",
    "vevo",
    "topic",
    "records",
    "entertainment",
    "label",
];

/// Normalizes Unicode NFC + lowercase + Vietnamese open-syllable tone placement (`thuý` -> `thúy`,
/// `hoà` -> `hòa`) and collapses `lo-fi` -> `lofi`.
fn normalize_nfc_lower_vn(raw: &str) -> String {
    let chars: Vec<char> = raw.trim().nfc().flat_map(char::to_lowercase).collect();
    if chars.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < chars.len() {
        if i + 4 < chars.len()
            && chars[i] == 'l'
            && chars[i + 1] == 'o'
            && matches!(chars[i + 2], '-' | '–' | '—')
            && chars[i + 3] == 'f'
            && chars[i + 4] == 'i'
            && (i == 0 || !chars[i - 1].is_alphanumeric())
            && (i + 5 >= chars.len() || !chars[i + 5].is_alphanumeric())
        {
            out.push_str("lofi");
            i += 5;
            continue;
        }
        if i + 1 < chars.len() && (i + 2 >= chars.len() || !chars[i + 2].is_alphanumeric()) {
            let prev_is_q = i > 0 && chars[i - 1] == 'q';
            let mapped = match (chars[i], chars[i + 1]) {
                ('o', 'à') => Some(('ò', 'a')),
                ('o', 'á') => Some(('ó', 'a')),
                ('o', 'ả') => Some(('ỏ', 'a')),
                ('o', 'ã') => Some(('õ', 'a')),
                ('o', 'ạ') => Some(('ọ', 'a')),
                ('o', 'è') => Some(('ò', 'e')),
                ('o', 'é') => Some(('ó', 'e')),
                ('o', 'ẻ') => Some(('ỏ', 'e')),
                ('o', 'ẽ') => Some(('õ', 'e')),
                ('o', 'ẹ') => Some(('ọ', 'e')),
                ('u', 'ỳ') if !prev_is_q => Some(('ù', 'y')),
                ('u', 'ý') if !prev_is_q => Some(('ú', 'y')),
                ('u', 'ỷ') if !prev_is_q => Some(('ủ', 'y')),
                ('u', 'ỹ') if !prev_is_q => Some(('ũ', 'y')),
                ('u', 'ỵ') if !prev_is_q => Some(('ụ', 'y')),
                _ => None,
            };
            if let Some((c1, c2)) = mapped {
                out.push(c1);
                out.push(c2);
                i += 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Folds Vietnamese/Latin diacritics and punctuation into space-separated ASCII alphanumeric words
/// for diacritic-insensitive artist and cross-catalog title matching.
fn fold_ascii_alnum(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch == 'đ' || ch == 'Đ' {
            out.push('d');
            prev_space = false;
            continue;
        }
        for d in ch.nfd() {
            if ('\u{0300}'..='\u{036f}').contains(&d) {
                continue;
            }
            if d.is_alphanumeric() {
                for lc in d.to_lowercase() {
                    out.push(lc);
                }
                prev_space = false;
            } else if matches!(d, '\'' | '’') {
                // Collapse intra-word apostrophes ("don't" -> "dont")
            } else if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn strip_alphabetic_hashtags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for (idx, tok) in raw.split_whitespace().enumerate() {
        if tok
            .strip_prefix('#')
            .is_some_and(|rest| rest.chars().next().is_some_and(char::is_alphabetic))
        {
            continue;
        }
        if idx > 0 && !out.is_empty() {
            out.push(' ');
        }
        out.push_str(tok);
    }
    out
}

fn strip_raw_brackets_simple(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut depth = 0usize;
    for ch in raw.chars() {
        if matches!(ch, '(' | '[' | '{' | '【' | '《') {
            depth += 1;
        } else if matches!(ch, ')' | ']' | '}' | '】' | '》') {
            depth = depth.saturating_sub(1);
        } else if depth == 0 {
            out.push(ch);
        }
    }
    out
}

pub(crate) fn extract_artist_collaborators(artist: &str) -> Vec<String> {
    let clean = strip_raw_brackets_simple(artist);
    if clean.trim().is_empty() || clean.trim().eq_ignore_ascii_case("unknown artist") {
        return Vec::new();
    }
    let mut out = Vec::new();
    for chunk in clean.split(['&', ',', '/', ';', '|']) {
        let folded = fold_ascii_alnum(chunk);
        if folded.is_empty() {
            continue;
        }
        let words: Vec<&str> = folded.split_whitespace().collect();
        let mut start = 0usize;
        for i in 0..=words.len() {
            let is_sep = i == words.len()
                || matches!(
                    words[i],
                    "ft" | "feat" | "featuring" | "x" | "va" | "with" | "and"
                );
            if is_sep {
                let mut slice = &words[start..i];
                while slice.len() > 1
                    && slice
                        .last()
                        .is_some_and(|w| ARTIST_CHANNEL_NOISE.contains(w))
                {
                    slice = &slice[..slice.len() - 1];
                }
                if !slice.is_empty() {
                    let joined = slice.join(" ");
                    if !out.contains(&joined) {
                        out.push(joined);
                    }
                }
                start = i + 1;
            }
        }
    }
    out
}

fn segment_matches_artist(seg: &str, artist_parts: &[String]) -> bool {
    if artist_parts.is_empty() {
        return false;
    }
    let seg_parts = extract_artist_collaborators(seg);
    seg_parts.iter().any(|sp| {
        sp.len() >= 2
            && artist_parts.iter().any(|ap| {
                sp == ap
                    || (sp.len() >= 5
                        && ap.len() >= 5
                        && (sp.contains(ap.as_str()) || ap.contains(sp.as_str())))
            })
    })
}

fn is_noise_or_version_bracket(inner: &str, artist_parts: &[String]) -> bool {
    let folded = fold_ascii_alnum(inner);
    if folded.is_empty() || folded.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    let padded = format!(" {folded} ");
    for phrase in [
        " nhac song ",
        " nhac chuong ",
        " nhac che ",
        " sped up ",
        " lo fi ",
        " out now ",
        " free dl ",
        " free download ",
    ] {
        if padded.contains(phrase) {
            return true;
        }
    }
    if folded.split_whitespace().any(|tok| {
        STRONG_VERSION_TOKENS.contains(&tok) || BRACKET_EXTRA_TOKENS.contains(&tok)
    }) {
        return true;
    }
    segment_matches_artist(inner, artist_parts)
}

fn strip_version_and_credit_brackets(raw: &str, artist_parts: &[String]) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < chars.len() {
        let close = match chars[i] {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            '【' => Some('】'),
            '《' => Some('》'),
            _ => None,
        };
        if let Some(cl) = close {
            let rel_end = chars[i + 1..].iter().position(|&c| c == cl);
            let end_idx = rel_end.map_or(chars.len(), |r| i + 1 + r);
            let inner: String = chars[i + 1..end_idx].iter().collect();
            if is_noise_or_version_bracket(&inner, artist_parts) {
                out.push(' ');
            } else {
                out.push(' ');
                out.push_str(&inner);
                out.push(' ');
            }
            i = if rel_end.is_some() { end_idx + 1 } else { chars.len() };
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    if out.chars().any(char::is_alphanumeric) {
        out
    } else {
        raw.to_string()
    }
}

fn split_clause_segments(raw: &str) -> Vec<String> {
    let chars: Vec<char> = raw.chars().collect();
    let mut segments = Vec::new();
    let mut cur = String::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let prev_ws = i == 0 || chars[i - 1].is_whitespace();
        let next_ws = i + 1 >= chars.len() || chars[i + 1].is_whitespace();
        let is_sep = matches!(ch, '|' | '–' | '—')
            || (matches!(ch, '-' | '~') && (prev_ws || next_ws))
            || (ch == '/' && prev_ws && next_ws);
        if is_sep {
            let trimmed = cur.trim();
            if !trimmed.is_empty() {
                segments.push(trimmed.to_string());
            }
            cur.clear();
        } else {
            cur.push(ch);
        }
        i += 1;
    }
    let trimmed = cur.trim();
    if !trimmed.is_empty() {
        segments.push(trimmed.to_string());
    }
    segments
}

fn strip_inline_feat_and_prod(seg: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for (idx, tok) in seg.split_whitespace().enumerate() {
        let clean = tok.trim_matches(|c: char| !c.is_alphanumeric());
        let is_credit = matches!(clean, "ft" | "feat" | "featuring" | "prod" | "produced")
            || tok == "w/";
        if is_credit {
            if idx == 0 {
                return String::new();
            }
            break;
        }
        kept.push(tok);
    }
    kept.join(" ")
}

fn is_version_or_promo_segment(seg: &str) -> bool {
    let folded = fold_ascii_alnum(seg);
    if folded.is_empty() {
        return true;
    }
    let padded = format!(" {folded} ");
    for phrase in [
        " nhac song ",
        " nhac chuong ",
        " nhac che ",
        " sped up ",
        " lo fi ",
        " free dl ",
        " free download ",
        " out now ",
    ] {
        if padded.contains(phrase) {
            return true;
        }
    }
    let words: Vec<&str> = folded.split_whitespace().collect();
    if words.iter().any(|w| STRONG_VERSION_TOKENS.contains(w)) {
        return true;
    }
    const MODIFIER_WORDS: &[&str] = &[
        "beat",
        "live",
        "video",
        "audio",
        "full",
        "edit",
        "mix",
        "vip",
        "extended",
        "radio",
        "chuan",
        "goc",
        "session",
        "piano",
        "guitar",
        "organ",
        "band",
        "unplugged",
    ];
    if words.iter().all(|w| MODIFIER_WORDS.contains(w)) {
        return true;
    }
    matches!(
        words.last().copied(),
        Some("beat" | "live" | "audio" | "video" | "edit" | "mix")
    ) && words.len() <= 4
        && (words.len() == 1
            || words.iter().any(|w| {
                matches!(
                    *w,
                    "chuan" | "goc" | "free" | "type" | "full" | "radio" | "original" | "extended" | "session" | "band"
                )
            }))
}

fn is_pure_version_header(seg: &str) -> bool {
    let folded = fold_ascii_alnum(seg);
    if folded.is_empty() {
        return true;
    }
    folded.split_whitespace().all(|w| {
        STRONG_VERSION_TOKENS.contains(&w)
            || matches!(
                w,
                "beat" | "live" | "video" | "audio" | "full" | "edit" | "mix" | "vip" | "chuan" | "goc" | "nhac" | "song" | "chuong"
            )
    })
}

fn fold_punctuation_keep_unicode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            prev_space = false;
        } else if matches!(ch, '\'' | '’') {
            // Collapse intra-word apostrophes
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn is_leading_two_token_tag(a: &str, b: &str) -> bool {
    matches!(
        (a, b),
        ("nhạc", "sống")
            | ("nhac", "song")
            | ("nhạc", "chuông")
            | ("nhac", "chuong")
            | ("karaoke", "beat")
            | ("official", "mv")
            | ("official", "video")
            | ("official", "audio")
    )
}

fn is_trailing_two_token_tag(a: &str, b: &str) -> bool {
    matches!(
        (a, b),
        ("nhạc", "sống")
            | ("nhac", "song")
            | ("nhạc", "chuông")
            | ("nhac", "chuong")
            | ("nhạc", "chế")
            | ("nhac", "che")
            | ("sped", "up")
            | ("lo", "fi")
            | ("karaoke", "beat")
            | ("beat", "chuẩn")
            | ("beat", "chuan")
            | ("beat", "gốc")
            | ("beat", "goc")
            | ("official", "video")
            | ("official", "audio")
            | ("lyric", "video")
            | ("lyrics", "video")
            | ("music", "video")
            | ("full", "audio")
            | ("full", "video")
            | ("full", "mv")
            | ("full", "hd")
            | ("full", "hq")
            | ("radio", "edit")
            | ("original", "mix")
            | ("extended", "mix")
            | ("acoustic", "live")
            | ("live", "session")
    )
}

/// Computes a fast, canonical song-title fingerprint so covers, remixes, karaoke beats, lofi edits,
/// and official MV uploads of the same song collapse to an identical normalized signature.
///
/// Example:
/// - `"Đoàn Thúy Trang - Tình Yêu Màu Nắng ft. BigDaddy (Official MV)"` -> `"tình yêu màu nắng"`
/// - `"Tình yêu màu nắng (Acoustic Cover by Hương Ly)"` -> `"tình yêu màu nắng"`
/// - `"TÌNH YÊU MÀU NẮNG | Lofi Ver"` -> `"tình yêu màu nắng"`
pub fn canonical_song_signature(title: &str, artist: &str) -> String {
    let low = normalize_nfc_lower_vn(title);
    if low.is_empty() {
        return String::new();
    }
    let no_hash = strip_alphabetic_hashtags(&low);
    let artist_parts = extract_artist_collaborators(artist);
    let no_brackets = strip_version_and_credit_brackets(&no_hash, &artist_parts);

    let mut segments: Vec<String> = split_clause_segments(&no_brackets)
        .into_iter()
        .map(|s| strip_inline_feat_and_prod(&s))
        .filter(|s| s.chars().any(char::is_alphanumeric))
        .collect();

    if segments.is_empty() {
        segments.push(no_brackets);
    }

    // Drop trailing version/promo clauses first (e.g. `| Lofi Ver`, `- Cover by X`, `- Nhạc Sống`),
    // and drop a leading promo header only when every word in `segments[0]` is a version/media tag.
    let mut idx = segments.len();
    while idx > 1 && segments.len() > 1 {
        idx -= 1;
        if is_version_or_promo_segment(&segments[idx]) {
            segments.remove(idx);
        }
    }
    while segments.len() > 1 && is_pure_version_header(&segments[0]) {
        segments.remove(0);
    }

    // Strip leading `{artist} - ...` or trailing `... - {artist}` (with SoundCloud `Artist - Title` fallback).
    if segments.len() >= 2 {
        if segment_matches_artist(&segments[0], &artist_parts) {
            segments.remove(0);
        } else if segment_matches_artist(&segments[segments.len() - 1], &artist_parts) {
            segments.pop();
        } else if segments[0].split_whitespace().count() <= 6 {
            segments.remove(0);
        }
    }

    let joined = segments.join(" ");
    let folded_punct = fold_punctuation_keep_unicode(&joined);
    let mut tokens: Vec<&str> = folded_punct.split_whitespace().collect();
    if tokens.is_empty() {
        return fold_punctuation_keep_unicode(&low);
    }

    // Strip inline unbracketed `cover by ...` / `remix by ...` / `ft ...` / `prod ...`
    for idx in 1..tokens.len() {
        if matches!(tokens[idx], "ft" | "feat" | "featuring" | "prod" | "produced") {
            tokens.truncate(idx);
            break;
        }
        if idx + 1 < tokens.len()
            && tokens[idx + 1] == "by"
            && matches!(tokens[idx], "cover" | "covered" | "remix" | "remake" | "performed")
        {
            tokens.truncate(idx);
            break;
        }
    }

    // Peel leading prefix tags (e.g. `MV Tình Yêu Màu Nắng`, `Karaoke Tình Yêu Màu Nắng`)
    let mut start = 0usize;
    while tokens.len().saturating_sub(start) > 1 {
        if tokens.len().saturating_sub(start) > 2
            && is_leading_two_token_tag(tokens[start], tokens[start + 1])
        {
            start += 2;
        } else if matches!(
            tokens[start],
            "mv" | "karaoke" | "cover" | "ringtone" | "nightcore"
        ) {
            start += 1;
        } else {
            break;
        }
    }
    let mut end = tokens.len();

    // Peel trailing version/media suffixes while keeping >= 1 core title token
    while end.saturating_sub(start) > 1 {
        if end.saturating_sub(start) > 2 && is_trailing_two_token_tag(tokens[end - 2], tokens[end - 1])
        {
            end -= 2;
        } else if STRONG_VERSION_TOKENS.contains(&tokens[end - 1]) {
            end -= 1;
        } else {
            break;
        }
    }

    tokens[start..end].join(" ")
}

fn has_standalone_beat_tag(low: &str) -> bool {
    let chars: Vec<char> = low.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let close = match chars[i] {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            '【' => Some('】'),
            _ => None,
        };
        if let Some(cl) = close {
            let rel_end = chars[i + 1..].iter().position(|&c| c == cl);
            let end_idx = rel_end.map_or(chars.len(), |r| i + 1 + r);
            let inner: String = chars[i + 1..end_idx].iter().collect();
            if fold_ascii_alnum(&inner)
                .split_whitespace()
                .any(|w| w == "beat")
            {
                return true;
            }
            i = if rel_end.is_some() { end_idx + 1 } else { chars.len() };
            continue;
        }
        i += 1;
    }
    let segments = split_clause_segments(low);
    segments.len() >= 2
        && segments[1..]
            .iter()
            .any(|seg| fold_ascii_alnum(seg) == "beat")
}

/// Returns `true` when `title` is a cover, karaoke, nhạc sống, beat/instrumental, ringtone,
/// parody, remix, lofi, slowed/sped-up, or mashup derivative upload.
///
/// Official artist uploads (`(Official MV)`, `(Official Audio)`, `(Lyrics)`, `ft. ...`) return `false`.
pub fn is_cover_or_derivative(title: &str) -> bool {
    let low = normalize_nfc_lower_vn(title);
    if low.is_empty() {
        return false;
    }
    let folded = fold_ascii_alnum(&low);
    if folded.is_empty() {
        return false;
    }
    let padded = format!(" {folded} ");
    const DERIVATIVE_PHRASES: &[&str] = &[
        " nhac song ",
        " nhac chuong ",
        " nhac che ",
        " sped up ",
        " lo fi ",
        " karaoke beat ",
        " beat chuan ",
        " beat goc ",
        " free beat ",
        " type beat ",
        " backing track ",
        " cover by ",
        " covered by ",
    ];
    if DERIVATIVE_PHRASES.iter().any(|p| padded.contains(p)) {
        return true;
    }

    const DERIVATIVE_TOKENS: &[&str] = &[
        "cover",
        "acoustic",
        "karaoke",
        "instrumental",
        "inst",
        "ringtone",
        "parody",
        "remix",
        "bootleg",
        "mashup",
        "lofi",
        "slowed",
        "reverb",
        "nightcore",
        "8d",
        "vinahouse",
    ];
    if folded
        .split_whitespace()
        .any(|tok| DERIVATIVE_TOKENS.contains(&tok))
    {
        return true;
    }

    has_standalone_beat_tag(&low)
}

/// Classification of a single listening session on a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenOutcome {
    /// `< 20s` on a track `>= 45s` (manual skip/switch).
    FastSkip,
    /// `>= 20s` and `< 70%` of duration.
    PartialListen,
    /// `>= 70%` of duration or natural end-of-track (`AudioEnded` / `AutoAdvanced`).
    FullCompletion,
    /// Short track (`< 45s`) switched early — neutral (not penalized).
    NeutralShort,
}

/// Classifies how a track was listened to before advancing or switching.
pub fn classify_listen(duration_ms: u64, listened_secs: f64, ended_naturally: bool) -> ListenOutcome {
    if ended_naturally {
        return ListenOutcome::FullCompletion;
    }
    let clean_secs = if listened_secs.is_finite() {
        listened_secs.max(0.0)
    } else {
        0.0
    };
    let dur_secs = (duration_ms as f64) / 1000.0;
    if (dur_secs > 0.0 && clean_secs >= COMPLETION_RATIO_THRESHOLD * dur_secs)
        || (dur_secs <= 0.0 && clean_secs >= 150.0)
    {
        return ListenOutcome::FullCompletion;
    }
    if clean_secs >= FAST_SKIP_THRESHOLD_SECS {
        return ListenOutcome::PartialListen;
    }
    if duration_ms >= FAST_SKIP_MIN_DURATION_MS {
        ListenOutcome::FastSkip
    } else {
        ListenOutcome::NeutralShort
    }
}

/// Per-artist learned affinity and play counters.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtistTaste {
    #[serde(rename = "i")]
    pub artist_key: u64,
    #[serde(rename = "a")]
    pub affinity: f32,
    #[serde(rename = "p", skip_serializing_if = "is_zero_u32")]
    pub plays: u32,
    #[serde(rename = "c", skip_serializing_if = "is_zero_u32")]
    pub completions: u32,
    #[serde(rename = "s", skip_serializing_if = "is_zero_u32")]
    pub fast_skips: u32,
    #[serde(rename = "l", skip_serializing_if = "is_zero_u32")]
    pub likes: u32,
    #[serde(rename = "u", skip_serializing_if = "is_zero_u64")]
    pub updated_at: u64,
}

impl ArtistTaste {
    pub fn decayed_affinity(&self, now_unix: u64) -> f32 {
        if !self.affinity.is_finite() {
            return 0.0;
        }
        (self.affinity * decay_factor(self.updated_at, now_unix))
            .clamp(MIN_ARTIST_AFFINITY, MAX_ARTIST_AFFINITY)
    }

    fn apply_delta(&mut self, delta: f32, now_unix: u64) {
        let base = self.decayed_affinity(now_unix);
        self.affinity = round2((base + delta).clamp(MIN_ARTIST_AFFINITY, MAX_ARTIST_AFFINITY));
        if now_unix > 0 {
            self.updated_at = now_unix;
        }
    }

    fn salience(&self, now_unix: u64) -> f32 {
        self.decayed_affinity(now_unix).abs()
            + (self.likes as f32) * 1.5
            + (self.completions as f32) * 0.35
    }
}

/// Per-track learned seed score, completion/skip counters, and cooldown timestamps.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackTaste {
    #[serde(rename = "i")]
    pub track_id: u64,
    #[serde(rename = "a", skip_serializing_if = "Option::is_none")]
    pub artist_key: Option<u64>,
    #[serde(rename = "s")]
    pub seed_score: f32,
    #[serde(rename = "c", skip_serializing_if = "is_zero_u32")]
    pub completions: u32,
    #[serde(rename = "k", skip_serializing_if = "is_zero_u32")]
    pub fast_skips: u32,
    #[serde(rename = "l", skip_serializing_if = "is_false")]
    pub liked: bool,
    #[serde(rename = "p", skip_serializing_if = "is_zero_u64")]
    pub last_played_unix: u64,
    #[serde(rename = "x", skip_serializing_if = "is_zero_u64")]
    pub last_skipped_unix: u64,
}

impl TrackTaste {
    fn updated_at(&self) -> u64 {
        self.last_played_unix.max(self.last_skipped_unix)
    }

    pub fn decayed_score(&self, now_unix: u64) -> f32 {
        if !self.seed_score.is_finite() {
            return 0.0;
        }
        (self.seed_score * decay_factor(self.updated_at(), now_unix))
            .clamp(MIN_TRACK_SCORE, MAX_TRACK_SCORE)
    }

    fn apply_delta(&mut self, delta: f32, now_unix: u64) {
        let base = self.decayed_score(now_unix);
        self.seed_score = round2((base + delta).clamp(MIN_TRACK_SCORE, MAX_TRACK_SCORE));
    }

    pub fn is_on_skip_cooldown(&self, now_unix: u64) -> bool {
        if self.last_skipped_unix == 0 || self.fast_skips == 0 || self.liked {
            return false;
        }
        if now_unix < self.last_skipped_unix {
            return true;
        }
        let mult = match self.fast_skips {
            1 => 1,
            2 => 4,  // 24h
            _ => 12, // 72h
        };
        now_unix.saturating_sub(self.last_skipped_unix) < SKIP_COOLDOWN_BASE_SECS * mult
    }

    fn salience(&self, now_unix: u64) -> f32 {
        self.decayed_score(now_unix).abs()
            + if self.liked { 3.0 } else { 0.0 }
            + if self.is_on_skip_cooldown(now_unix) { 3.5 } else { 0.0 }
            + (self.completions as f32) * 0.4
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct TokenTaste {
    #[serde(rename = "t")]
    token: String,
    #[serde(rename = "w")]
    weight: f32,
    #[serde(rename = "u", skip_serializing_if = "is_zero_u64")]
    updated_at: u64,
}

impl TokenTaste {
    fn decayed_weight(&self, now_unix: u64) -> f32 {
        if !self.weight.is_finite() {
            return 0.0;
        }
        (self.weight * decay_factor(self.updated_at, now_unix))
            .clamp(MIN_TOKEN_WEIGHT, MAX_TOKEN_WEIGHT)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct PersistedTaste {
    #[serde(rename = "v")]
    version: u8,
    #[serde(default)]
    artists: Vec<ArtistTaste>,
    #[serde(default)]
    tracks: Vec<TrackTaste>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tokens: Vec<TokenTaste>,
}

/// Lightweight UI summary of the user's learned `TasteProfile` (zero allocations).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TasteSummary {
    pub favorite_artists: usize,
    pub total_artists: usize,
    pub completed_tracks: usize,
    pub total_fast_skips: usize,
}

static GLOBAL_SUMMARY: Mutex<TasteSummary> = Mutex::new(TasteSummary {
    favorite_artists: 0,
    total_artists: 0,
    completed_tracks: 0,
    total_fast_skips: 0,
});

/// Publishes the latest `TasteSummary` for stateless UI views (e.g. Settings).
pub fn publish_global_summary(summary: TasteSummary) {
    *GLOBAL_SUMMARY.lock().unwrap_or_else(|e| e.into_inner()) = summary;
}

/// Reads the latest `TasteSummary` without disk I/O.
pub fn global_summary() -> TasteSummary {
    *GLOBAL_SUMMARY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Formats the live Taste Profile summary line for the Settings -> Playback card.
pub fn format_settings_taste_summary(lang: Language, s: TasteSummary) -> String {
    if s.total_artists == 0 && s.completed_tracks == 0 && s.total_fast_skips == 0 {
        return match lang {
            Language::English => "Taste profile: learns automatically as you listen".to_string(),
            Language::Vietnamese => "Hồ sơ gu nhạc: tự động học khi bạn nghe nhạc".to_string(),
            Language::Chinese => "口味画像：会在聆听过程中自动学习".to_string(),
        };
    }
    match lang {
        Language::English => format!(
            "Learned: {} favorite artists · {} completed tracks · {} fast-skips",
            s.favorite_artists, s.completed_tracks, s.total_fast_skips
        ),
        Language::Vietnamese => format!(
            "Đã học: {} nghệ sĩ yêu thích · {} bài nghe trọn · {} lần lướt nhanh",
            s.favorite_artists, s.completed_tracks, s.total_fast_skips
        ),
        Language::Chinese => format!(
            "已学习：{} 位喜爱艺人 · {} 首完整播放歌曲 · {} 次快速跳过",
            s.favorite_artists, s.completed_tracks, s.total_fast_skips
        ),
    }
}

/// Formats the subtitle on the Home tab's "Smart Radio For You" hero card.
pub fn format_home_hero_subtitle(lang: Language, s: TasteSummary) -> String {
    if s.favorite_artists == 0 && s.completed_tracks == 0 {
        return match lang {
            Language::English => {
                "Multi-seed mix that adapts to completions, likes & <20s skips · 80% fit, 20% discovery"
                    .to_string()
            }
            Language::Vietnamese => {
                "Đài phát đa hạt giống tự học từ bài nghe trọn, lượt thích & lướt <20s · 80% hợp gu, 20% mới"
                    .to_string()
            }
            Language::Chinese => {
                "多种子智能混播，会根据完整播放、喜欢和少于 20 秒的跳过行为调整 · 80% 符合口味，20% 探索新内容"
                    .to_string()
            }
        };
    }
    match lang {
        Language::English => format!(
            "Powered by {} favorite artists & {} completed tracks · 80% your vibe, 20% fresh discovery",
            s.favorite_artists.max(1),
            s.completed_tracks
        ),
        Language::Vietnamese => format!(
            "Phối từ {} nghệ sĩ yêu thích & {} bài nghe trọn · 80% hợp gu, 20% khám phá mới",
            s.favorite_artists.max(1),
            s.completed_tracks
        ),
        Language::Chinese => format!(
            "基于 {} 位喜爱艺人和 {} 首完整播放歌曲 · 80% 符合口味，20% 探索新内容",
            s.favorite_artists.max(1),
            s.completed_tracks
        ),
    }
}

/// Formats the toast shown when a 1-click Smart Mix launches.
pub fn format_smart_mix_toast(lang: Language, count: usize) -> String {
    match lang {
        Language::English => format!("Smart Radio: queued {count} personalized tracks"),
        Language::Vietnamese => format!("Đài phát Thông minh: đã lên danh sách {count} bài hợp gu"),
        Language::Chinese => format!("智能电台：已加入 {count} 首个性化歌曲"),
    }
}

/// Bounded in-memory and disk-persisted (`taste.json`) behavioral taste model.
#[derive(Debug, Clone, Default)]
pub struct TasteProfile {
    artists: HashMap<u64, ArtistTaste>,
    tracks: HashMap<u64, TrackTaste>,
    tokens: HashMap<String, TokenTaste>,
}

impl TasteProfile {
    /// Loads `taste.json` next to `config.json`, tolerating missing, partial, or corrupt files.
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = std::fs::read(path) else {
            return Self::default();
        };
        Self::from_json_bytes(&raw)
    }

    /// Parses `TasteProfile` from JSON bytes (`#[serde(default)]` resilient).
    pub fn from_json_bytes(raw: &[u8]) -> Self {
        let persisted: PersistedTaste = serde_json::from_slice(raw).unwrap_or_default();
        let mut profile = Self {
            artists: HashMap::with_capacity(persisted.artists.len().min(MAX_ARTIST_STATS)),
            tracks: HashMap::with_capacity(persisted.tracks.len().min(MAX_TRACK_STATS)),
            tokens: HashMap::with_capacity(persisted.tokens.len().min(MAX_TOKEN_STATS)),
        };
        for mut a in persisted.artists {
            if a.artist_key == 0 {
                continue;
            }
            a.affinity = round2(a.affinity.clamp(MIN_ARTIST_AFFINITY, MAX_ARTIST_AFFINITY));
            profile.artists.insert(a.artist_key, a);
        }
        for mut t in persisted.tracks {
            if t.track_id == 0 {
                continue;
            }
            t.seed_score = round2(t.seed_score.clamp(MIN_TRACK_SCORE, MAX_TRACK_SCORE));
            profile.tracks.insert(t.track_id, t);
        }
        for mut tk in persisted.tokens {
            if tk.token.is_empty() || tk.token.len() > 64 || tk.token.chars().count() > 16 {
                continue;
            }
            tk.weight = round2(tk.weight.clamp(MIN_TOKEN_WEIGHT, MAX_TOKEN_WEIGHT));
            profile.tokens.insert(tk.token.clone(), tk);
        }
        profile.prune(crate::library::unix_now());
        profile
    }

    /// Enforces artist/track/token caps so RAM stays tiny.
    pub fn prune(&mut self, now_unix: u64) {
        if self.artists.len() > MAX_ARTIST_STATS {
            let mut list: Vec<ArtistTaste> = std::mem::take(&mut self.artists).into_values().collect();
            list.sort_by(|a, b| {
                b.salience(now_unix)
                    .total_cmp(&a.salience(now_unix))
                    .then_with(|| b.updated_at.cmp(&a.updated_at))
                    .then_with(|| a.artist_key.cmp(&b.artist_key))
            });
            list.truncate(MAX_ARTIST_STATS);
            self.artists = list.into_iter().map(|a| (a.artist_key, a)).collect();
        }
        if self.tracks.len() > MAX_TRACK_STATS {
            let mut list: Vec<TrackTaste> = std::mem::take(&mut self.tracks).into_values().collect();
            list.sort_by(|a, b| {
                b.salience(now_unix)
                    .total_cmp(&a.salience(now_unix))
                    .then_with(|| b.updated_at().cmp(&a.updated_at()))
                    .then_with(|| a.track_id.cmp(&b.track_id))
            });
            list.truncate(MAX_TRACK_STATS);
            self.tracks = list.into_iter().map(|t| (t.track_id, t)).collect();
        }
        if self.tokens.len() > MAX_TOKEN_STATS {
            let mut list: Vec<TokenTaste> = std::mem::take(&mut self.tokens).into_values().collect();
            list.sort_by(|a, b| {
                b.decayed_weight(now_unix)
                    .abs()
                    .total_cmp(&a.decayed_weight(now_unix).abs())
                    .then_with(|| b.updated_at.cmp(&a.updated_at))
            });
            list.truncate(MAX_TOKEN_STATS);
            self.tokens = list.into_iter().map(|t| (t.token.clone(), t)).collect();
        }
    }

    /// Serializes `TasteProfile` into compact JSON guaranteed `< 40 KB`.
    pub fn to_json_bytes(&self, now_unix: u64) -> Result<Vec<u8>, String> {
        let mut artists: Vec<ArtistTaste> = self.artists.values().cloned().collect();
        artists.sort_by(|a, b| {
            b.salience(now_unix)
                .total_cmp(&a.salience(now_unix))
                .then_with(|| a.artist_key.cmp(&b.artist_key))
        });
        artists.truncate(MAX_ARTIST_STATS);

        let mut tracks: Vec<TrackTaste> = self.tracks.values().cloned().collect();
        tracks.sort_by(|a, b| {
            b.salience(now_unix)
                .total_cmp(&a.salience(now_unix))
                .then_with(|| a.track_id.cmp(&b.track_id))
        });
        tracks.truncate(MAX_TRACK_STATS);

        let mut tokens: Vec<TokenTaste> = self
            .tokens
            .values()
            .filter(|t| t.weight.abs() >= 0.05)
            .cloned()
            .collect();
        tokens.sort_by(|a, b| {
            b.decayed_weight(now_unix)
                .abs()
                .total_cmp(&a.decayed_weight(now_unix).abs())
                .then_with(|| a.token.cmp(&b.token))
        });
        tokens.truncate(MAX_TOKEN_STATS);

        loop {
            let payload = PersistedTaste {
                version: 1,
                artists: artists.clone(),
                tracks: tracks.clone(),
                tokens: tokens.clone(),
            };
            let bytes = serde_json::to_vec(&payload)
                .map_err(|e| format!("Serialize taste profile failed: {e}"))?;
            if bytes.len() <= MAX_TASTE_JSON_BYTES
                || (artists.len() <= 32 && tracks.len() <= 32 && tokens.is_empty())
            {
                return Ok(bytes);
            }
            if !tokens.is_empty() {
                tokens.truncate(tokens.len() / 2);
            } else if tracks.len() > 32 {
                tracks.truncate(tracks.len().saturating_sub(40).max(32));
            } else {
                artists.truncate(artists.len().saturating_sub(25).max(32));
            }
        }
    }

    /// Atomically persists `taste.json` via temp-file + rename (used by unit tests).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn save_atomic(&mut self, path: &Path, now_unix: u64) -> Result<(), String> {
        if path.as_os_str().is_empty() {
            return Ok(());
        }
        self.prune(now_unix);
        let bytes = self.to_json_bytes(now_unix)?;
        write_atomic(path, &bytes)
    }

    /// Prunes in-memory caps and enqueues off-thread JSON serialization + atomic disk write
    /// on `motly-persist` (coalesced by `path`).
    #[allow(dead_code)]
    pub fn save_background(&mut self, path: &Path, now_unix: u64) {
        if path.as_os_str().is_empty() {
            return;
        }
        self.prune(now_unix);
        let snapshot = self.clone();
        let target = path.to_path_buf();
        crate::library::enqueue_write_deferred(target, move || {
            snapshot.to_json_bytes(now_unix).ok()
        });
    }

    /// Clears all learned preferences.
    pub fn clear(&mut self) {
        self.artists.clear();
        self.tracks.clear();
        self.tokens.clear();
    }

    /// Records an implicit listening signal when a track finishes, auto-advances, or is skipped.
    pub fn record_listen(
        &mut self,
        track: &Track,
        listened_secs: f64,
        ended_naturally: bool,
        now_unix: u64,
    ) -> ListenOutcome {
        if track.id == 0 {
            return ListenOutcome::NeutralShort;
        }
        let outcome = classify_listen(track.duration_ms, listened_secs, ended_naturally);
        let artist_key = effective_artist_key(track);

        match outcome {
            ListenOutcome::FastSkip => {
                let entry = self.tracks.entry(track.id).or_insert_with(|| TrackTaste {
                    track_id: track.id,
                    artist_key,
                    liked: track.liked,
                    ..TrackTaste::default()
                });
                entry.artist_key = artist_key.or(entry.artist_key);
                entry.apply_delta(DELTA_FAST_SKIP_TRACK, now_unix);
                entry.fast_skips = entry.fast_skips.saturating_add(1);
                entry.last_skipped_unix = now_unix;

                if let Some(akey) = artist_key {
                    let art = self.artists.entry(akey).or_insert_with(|| ArtistTaste {
                        artist_key: akey,
                        ..ArtistTaste::default()
                    });
                    art.apply_delta(DELTA_FAST_SKIP_ARTIST, now_unix);
                    art.fast_skips = art.fast_skips.saturating_add(1);
                }
                self.update_tokens(&track.title, DELTA_FAST_SKIP_TOKEN, now_unix);
            }
            ListenOutcome::PartialListen => {
                let entry = self.tracks.entry(track.id).or_insert_with(|| TrackTaste {
                    track_id: track.id,
                    artist_key,
                    liked: track.liked,
                    ..TrackTaste::default()
                });
                entry.artist_key = artist_key.or(entry.artist_key);
                entry.apply_delta(DELTA_PARTIAL_TRACK, now_unix);
                entry.last_played_unix = now_unix;

                if let Some(akey) = artist_key {
                    let art = self.artists.entry(akey).or_insert_with(|| ArtistTaste {
                        artist_key: akey,
                        ..ArtistTaste::default()
                    });
                    art.apply_delta(DELTA_PARTIAL_ARTIST, now_unix);
                    art.plays = art.plays.saturating_add(1);
                }
            }
            ListenOutcome::FullCompletion => {
                let entry = self.tracks.entry(track.id).or_insert_with(|| TrackTaste {
                    track_id: track.id,
                    artist_key,
                    liked: track.liked,
                    ..TrackTaste::default()
                });
                entry.artist_key = artist_key.or(entry.artist_key);
                entry.apply_delta(DELTA_COMPLETION_TRACK, now_unix);
                entry.completions = entry.completions.saturating_add(1);
                entry.last_played_unix = now_unix;
                entry.last_skipped_unix = 0;
                if track.liked {
                    entry.liked = true;
                }

                if let Some(akey) = artist_key {
                    let art = self.artists.entry(akey).or_insert_with(|| ArtistTaste {
                        artist_key: akey,
                        ..ArtistTaste::default()
                    });
                    art.apply_delta(DELTA_COMPLETION_ARTIST, now_unix);
                    art.plays = art.plays.saturating_add(1);
                    art.completions = art.completions.saturating_add(1);
                }
                self.update_tokens(&track.title, DELTA_COMPLETION_TOKEN, now_unix);
            }
            ListenOutcome::NeutralShort => {}
        }

        self.prune(now_unix);
        outcome
    }

    /// Records an explicit Like (`+2.5`) or Unlike (`-2.0`).
    pub fn record_like(&mut self, track: Option<&Track>, track_id: u64, liked: bool, now_unix: u64) {
        if track_id == 0 {
            return;
        }
        let artist_key = track
            .and_then(effective_artist_key)
            .or_else(|| self.tracks.get(&track_id).and_then(|t| t.artist_key));
        let delta = if liked { DELTA_LIKE } else { DELTA_UNLIKE };

        let entry = self.tracks.entry(track_id).or_insert_with(|| TrackTaste {
            track_id,
            artist_key,
            ..TrackTaste::default()
        });
        entry.artist_key = artist_key.or(entry.artist_key);
        entry.apply_delta(delta, now_unix);
        entry.liked = liked;
        if liked {
            entry.last_skipped_unix = 0;
            entry.last_played_unix = entry.last_played_unix.max(now_unix);
        }

        if let Some(akey) = artist_key {
            let art = self.artists.entry(akey).or_insert_with(|| ArtistTaste {
                artist_key: akey,
                ..ArtistTaste::default()
            });
            art.apply_delta(delta, now_unix);
            if liked {
                art.likes = art.likes.saturating_add(1);
            } else {
                art.likes = art.likes.saturating_sub(1);
            }
        }

        if let Some(t) = track {
            let tok_delta = if liked { 0.45 } else { -0.35 };
            self.update_tokens(&t.title, tok_delta, now_unix);
        }

        self.prune(now_unix);
    }

    fn update_tokens(&mut self, title: &str, delta: f32, now_unix: u64) {
        for tok in extract_vibe_tokens(title) {
            let entry = self.tokens.entry(tok.clone()).or_insert_with(|| TokenTaste {
                token: tok,
                ..TokenTaste::default()
            });
            let base = entry.decayed_weight(now_unix);
            entry.weight = round2((base + delta).clamp(MIN_TOKEN_WEIGHT, MAX_TOKEN_WEIGHT));
            if now_unix > 0 {
                entry.updated_at = now_unix;
            }
        }
    }

    pub fn artist_affinity(&self, artist_key: u64, now_unix: u64) -> f32 {
        self.artists
            .get(&artist_key)
            .map(|a| a.decayed_affinity(now_unix))
            .unwrap_or(0.0)
    }

    pub fn artist_play_count_for_track(&self, track: &Track) -> u32 {
        effective_artist_key(track)
            .and_then(|k| self.artists.get(&k))
            .map(|a| a.plays + a.likes)
            .unwrap_or(0)
    }

    pub fn track_score(&self, track_id: u64, now_unix: u64) -> f32 {
        self.tracks
            .get(&track_id)
            .map(|t| t.decayed_score(now_unix))
            .unwrap_or(0.0)
    }

    pub fn track_completions(&self, track_id: u64) -> u32 {
        self.tracks.get(&track_id).map(|t| t.completions).unwrap_or(0)
    }

    pub fn is_on_skip_cooldown(&self, track_id: u64, now_unix: u64) -> bool {
        self.tracks
            .get(&track_id)
            .is_some_and(|t| t.is_on_skip_cooldown(now_unix))
    }

    pub fn was_played_recently(&self, track_id: u64, now_unix: u64, window_secs: u64) -> bool {
        self.tracks.get(&track_id).is_some_and(|t| {
            t.last_played_unix > 0
                && now_unix >= t.last_played_unix
                && now_unix - t.last_played_unix < window_secs
        })
    }

    pub fn title_token_bonus(&self, title: &str, now_unix: u64) -> f32 {
        let mut sum = 0.0f32;
        for tok in extract_vibe_tokens(title) {
            if let Some(tk) = self.tokens.get(&tok) {
                sum += tk.decayed_weight(now_unix) * 0.22;
            }
        }
        sum.clamp(-0.8, 0.9)
    }

    #[cfg(test)]
    pub fn artist_len(&self) -> usize {
        self.artists.len()
    }

    #[cfg(test)]
    pub fn track_len(&self) -> usize {
        self.tracks.len()
    }

    /// Computes summary counters for Home hero & Settings UI.
    pub fn summary(&self, now_unix: u64) -> TasteSummary {
        let favorite_artists = self
            .artists
            .values()
            .filter(|a| a.decayed_affinity(now_unix) >= 0.8 || a.completions > 0 || a.likes > 0)
            .count();
        let completed_tracks = self
            .tracks
            .values()
            .filter(|t| t.completions > 0 || t.liked)
            .count();
        let total_fast_skips: usize = self
            .tracks
            .values()
            .map(|t| t.fast_skips as usize)
            .sum();
        TasteSummary {
            favorite_artists,
            total_artists: self.artists.len(),
            completed_tracks,
            total_fast_skips,
        }
    }

    /// Top positively-scored track IDs in `TasteProfile` (optionally excluding `avoid_artist`).
    pub fn top_affinity_tracks(
        &self,
        avoid_artist: Option<u64>,
        exclude_ids: &HashSet<u64>,
        now_unix: u64,
        limit: usize,
    ) -> Vec<(u64, Option<u64>, f32)> {
        let mut scored: Vec<(u64, Option<u64>, f32)> = self
            .tracks
            .values()
            .filter(|t| {
                !exclude_ids.contains(&t.track_id)
                    && !t.is_on_skip_cooldown(now_unix)
                    && (t.liked || t.completions > 0 || t.decayed_score(now_unix) > 0.4)
                    && (avoid_artist.is_none() || t.artist_key != avoid_artist)
            })
            .map(|t| {
                let art_bonus = t
                    .artist_key
                    .map(|ak| self.artist_affinity(ak, now_unix) * 0.45)
                    .unwrap_or(0.0);
                let sc = t.decayed_score(now_unix)
                    + art_bonus
                    + if t.liked { 1.2 } else { 0.0 };
                (t.track_id, t.artist_key, sc)
            })
            .filter(|(_, _, sc)| *sc > 0.2)
            .collect();

        scored.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        scored.truncate(limit);
        scored
    }
}

/// Role of a seed track in multi-seed Smart Radio fan-out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeedKind {
    PrimaryAnchor,
    RecentSession,
    AffinityFavorite,
    AutomixCurator,
}

/// A weighted seed track passed to `/tracks/{seed_id}/related` (and YTM Automix anchor resolution).
#[derive(Debug, Clone)]
pub struct RadioSeed {
    pub track_id: u64,
    pub artist_key: Option<u64>,
    pub weight: f32,
    pub kind: SeedKind,
    pub title: String,
    pub artist: String,
}

fn lookup_seed_meta<'a>(
    track_id: u64,
    primary: Option<&'a Track>,
    history_tracks: &'a [Track],
    likes: &'a [Track],
    fallback_pool: &'a [Track],
) -> (String, String) {
    for t in primary
        .into_iter()
        .chain(history_tracks.iter())
        .chain(likes.iter())
        .chain(fallback_pool.iter())
    {
        if t.id == track_id {
            return (t.title.clone(), t.artist.clone());
        }
    }
    (String::new(), String::new())
}

/// Collects canonical song signatures to strictly exclude from Smart Radio candidate selection:
/// all tracks currently in `queue` + the last `25` tracks in session/history + `primary` + all `seeds`.
pub fn collect_excluded_song_signatures<'a>(
    seeds: &[RadioSeed],
    primary: Option<&Track>,
    queue: impl IntoIterator<Item = &'a Track>,
    recent_history: impl IntoIterator<Item = &'a Track>,
) -> HashSet<String> {
    let mut out = HashSet::with_capacity(48);
    for t in queue {
        let sig = canonical_song_signature(&t.title, &t.artist);
        if !sig.is_empty() {
            out.insert(sig);
        }
    }
    for t in recent_history.into_iter().take(MAX_EXCLUDED_HISTORY_SIGNATURES) {
        let sig = canonical_song_signature(&t.title, &t.artist);
        if !sig.is_empty() {
            out.insert(sig);
        }
    }
    if let Some(p) = primary {
        let sig = canonical_song_signature(&p.title, &p.artist);
        if !sig.is_empty() {
            out.insert(sig);
        }
    }
    for s in seeds {
        if !s.title.is_empty() {
            let sig = canonical_song_signature(&s.title, &s.artist);
            if !sig.is_empty() {
                out.insert(sig);
            }
        }
    }
    out
}

/// Selects up to `MAX_RADIO_SEEDS` (4) diverse seed tracks:
/// 1. Primary anchor (`weight = 1.0`) when continuing from a finished track.
/// 2. 1–2 recent completed / liked / non-skipped tracks from session history (`weight = 0.75`).
/// 3. Top-scored favorite track from `TasteProfile` or `likes` from a different artist (`weight = 0.60`).
///
/// Falls back cleanly to a single seed (or `fallback_pool` for cold-start Smart Mix) when no
/// history or learned taste exists yet.
pub fn select_radio_seeds(
    primary: Option<&Track>,
    history_tracks: &[Track],
    likes: &[Track],
    fallback_pool: &[Track],
    taste: &TasteProfile,
    now_unix: u64,
) -> Vec<RadioSeed> {
    let mut seeds: Vec<RadioSeed> = Vec::with_capacity(MAX_RADIO_SEEDS);
    let mut used_ids: HashSet<u64> = HashSet::with_capacity(8);
    let mut used_artists: HashSet<u64> = HashSet::with_capacity(8);
    let mut used_sigs: HashSet<String> = HashSet::with_capacity(8);

    let primary_artist = primary.and_then(effective_artist_key);
    if let Some(anchor) = primary.filter(|t| t.id > 0) {
        used_ids.insert(anchor.id);
        if let Some(ak) = primary_artist {
            used_artists.insert(ak);
        }
        let sig = canonical_song_signature(&anchor.title, &anchor.artist);
        if !sig.is_empty() {
            used_sigs.insert(sig);
        }
        seeds.push(RadioSeed {
            track_id: anchor.id,
            artist_key: primary_artist,
            weight: 1.0,
            kind: SeedKind::PrimaryAnchor,
            title: anchor.title.clone(),
            artist: anchor.artist.clone(),
        });
    } else if let Some(&(tid, akey, _)) = taste
        .top_affinity_tracks(None, &used_ids, now_unix, 1)
        .first()
    {
        // 1-Click Smart Mix without an active anchor: pick top favorite track as primary seed!
        used_ids.insert(tid);
        if let Some(ak) = akey {
            used_artists.insert(ak);
        }
        let (title, artist) = lookup_seed_meta(tid, primary, history_tracks, likes, fallback_pool);
        if !title.is_empty() {
            let sig = canonical_song_signature(&title, &artist);
            if !sig.is_empty() {
                used_sigs.insert(sig);
            }
        }
        seeds.push(RadioSeed {
            track_id: tid,
            artist_key: akey,
            weight: 1.0,
            kind: SeedKind::AffinityFavorite,
            title,
            artist,
        });
    }

    // Recent session / history seeds (1–2 tracks that were completed, liked, or non-skipped).
    let max_session_seeds = if primary.is_some() { 2 } else { 3 };
    let mut session_added = 0usize;
    // Pass 1: strictly completed or liked history tracks with distinct artists when possible.
    for pass in 0..2 {
        if session_added >= max_session_seeds || seeds.len() >= MAX_RADIO_SEEDS - 1 {
            break;
        }
        for t in history_tracks.iter().take(20) {
            if t.id == 0 || used_ids.contains(&t.id) {
                continue;
            }
            if taste.is_on_skip_cooldown(t.id, now_unix) || taste.track_score(t.id, now_unix) < -0.5 {
                continue;
            }
            let explicitly_positive =
                t.liked || taste.track_completions(t.id) > 0 || taste.track_score(t.id, now_unix) > 0.2;
            if pass == 0 && !explicitly_positive {
                continue;
            }
            let akey = effective_artist_key(t);
            if pass == 0 && akey.is_some_and(|ak| used_artists.contains(&ak)) {
                continue;
            }
            let sig = canonical_song_signature(&t.title, &t.artist);
            if !sig.is_empty() && used_sigs.contains(&sig) {
                continue;
            }
            used_ids.insert(t.id);
            if let Some(ak) = akey {
                used_artists.insert(ak);
            }
            if !sig.is_empty() {
                used_sigs.insert(sig);
            }
            seeds.push(RadioSeed {
                track_id: t.id,
                artist_key: akey,
                weight: 0.75,
                kind: SeedKind::RecentSession,
                title: t.title.clone(),
                artist: t.artist.clone(),
            });
            session_added += 1;
            if session_added >= max_session_seeds || seeds.len() >= MAX_RADIO_SEEDS - 1 {
                break;
            }
        }
    }

    // Affinity seed: top-scored favorite from TasteProfile or Likes from a DIFFERENT artist than Seed #1.
    let anchor_artist = seeds.first().and_then(|s| s.artist_key);
    if seeds.len() < MAX_RADIO_SEEDS {
        for (tid, akey, _) in taste.top_affinity_tracks(anchor_artist, &used_ids, now_unix, 6) {
            if akey.is_some_and(|ak| used_artists.contains(&ak)) && seeds.len() >= 2 {
                continue;
            }
            let (title, artist) = lookup_seed_meta(tid, primary, history_tracks, likes, fallback_pool);
            let sig = if title.is_empty() {
                String::new()
            } else {
                canonical_song_signature(&title, &artist)
            };
            if !sig.is_empty() && used_sigs.contains(&sig) {
                continue;
            }
            used_ids.insert(tid);
            if let Some(ak) = akey {
                used_artists.insert(ak);
            }
            if !sig.is_empty() {
                used_sigs.insert(sig);
            }
            seeds.push(RadioSeed {
                track_id: tid,
                artist_key: akey,
                weight: if seeds.is_empty() { 1.0 } else { 0.60 },
                kind: SeedKind::AffinityFavorite,
                title,
                artist,
            });
            if seeds.len() >= MAX_RADIO_SEEDS {
                break;
            }
        }
    }

    // Supplement from `likes` (preferring artists different from Seed #1).
    if seeds.len() < MAX_RADIO_SEEDS {
        for t in likes.iter().take(24) {
            if t.id == 0 || used_ids.contains(&t.id) || taste.is_on_skip_cooldown(t.id, now_unix) {
                continue;
            }
            let akey = effective_artist_key(t);
            if anchor_artist.is_some() && akey == anchor_artist {
                continue;
            }
            if akey.is_some_and(|ak| used_artists.contains(&ak)) && seeds.len() >= 2 {
                continue;
            }
            let sig = canonical_song_signature(&t.title, &t.artist);
            if !sig.is_empty() && used_sigs.contains(&sig) {
                continue;
            }
            used_ids.insert(t.id);
            if let Some(ak) = akey {
                used_artists.insert(ak);
            }
            if !sig.is_empty() {
                used_sigs.insert(sig);
            }
            seeds.push(RadioSeed {
                track_id: t.id,
                artist_key: akey,
                weight: if seeds.is_empty() { 1.0 } else { 0.60 },
                kind: SeedKind::AffinityFavorite,
                title: t.title.clone(),
                artist: t.artist.clone(),
            });
            if seeds.len() >= MAX_RADIO_SEEDS {
                break;
            }
        }
    }

    // Cold-start fallback for 1-click Smart Mix when history, taste, and likes are all empty.
    if seeds.is_empty() {
        for t in fallback_pool.iter().take(12) {
            if t.id == 0 || used_ids.contains(&t.id) || t.is_go_plus {
                continue;
            }
            let akey = effective_artist_key(t);
            if akey.is_some_and(|ak| used_artists.contains(&ak)) && !seeds.is_empty() {
                continue;
            }
            let sig = canonical_song_signature(&t.title, &t.artist);
            if !sig.is_empty() && used_sigs.contains(&sig) {
                continue;
            }
            used_ids.insert(t.id);
            if let Some(ak) = akey {
                used_artists.insert(ak);
            }
            if !sig.is_empty() {
                used_sigs.insert(sig);
            }
            seeds.push(RadioSeed {
                track_id: t.id,
                artist_key: akey,
                weight: if seeds.is_empty() { 1.0 } else { 0.75 },
                kind: SeedKind::RecentSession,
                title: t.title.clone(),
                artist: t.artist.clone(),
            });
            if seeds.len() >= 3 {
                break;
            }
        }
    }

    seeds.truncate(MAX_RADIO_SEEDS);
    seeds
}

/// Computes the median `duration_ms` of the last 3–5 completed / non-skipped session tracks.
pub fn compute_session_median_duration_ms(
    primary: Option<&Track>,
    history_tracks: &[Track],
    taste: &TasteProfile,
    now_unix: u64,
) -> Option<u64> {
    let mut durs: Vec<u64> = Vec::with_capacity(5);
    if let Some(p) = primary.filter(|t| t.duration_ms >= 30_000) {
        durs.push(p.duration_ms);
    }
    for t in history_tracks.iter().take(12) {
        if durs.len() >= 5 {
            break;
        }
        if t.duration_ms < 30_000 || primary.is_some_and(|p| p.id == t.id) {
            continue;
        }
        if taste.is_on_skip_cooldown(t.id, now_unix) || taste.track_score(t.id, now_unix) < -0.5 {
            continue;
        }
        durs.push(t.duration_ms);
    }
    if durs.is_empty() {
        return None;
    }
    durs.sort_unstable();
    let mid = durs.len() / 2;
    Some((durs[mid] + durs[durs.len() - 1 - mid]) / 2)
}

/// Smooth log-ratio score bonus/penalty comparing a candidate's duration to the session median.
/// Prevents abrupt 90-minute DJ set injections into 3-minute song sessions (and vice versa).
pub fn duration_coherence_delta(candidate_ms: u64, median_ms: u64) -> f32 {
    if candidate_ms == 0 || median_ms == 0 {
        return 0.0;
    }
    let c = (candidate_ms.max(15_000)) as f32;
    let m = (median_ms.max(15_000)) as f32;
    let log_diff = (c / m).ln().abs();
    if log_diff <= 0.35 {
        0.90 * (1.0 - (log_diff / 0.35) * 0.40)
    } else if log_diff <= 0.75 {
        0.54 * (1.0 - (log_diff - 0.35) / 0.40)
    } else {
        -((log_diff - 0.75) * 2.2).min(6.0)
    }
}

/// Self-contained ranking request snapshot (safe to move across async tasks or threads).
#[derive(Debug, Clone)]
pub struct SmartRadioRequest {
    pub seeds: Vec<RadioSeed>,
    pub taste: TasteProfile,
    pub existing_queue_ids: HashSet<u64>,
    pub recent_played_ids: HashSet<u64>,
    pub excluded_song_signatures: HashSet<String>,
    pub primary_seed_is_derivative: bool,
    pub median_duration_ms: Option<u64>,
    pub last_artist_key: Option<u64>,
    pub batch_size: usize,
    pub now_unix: u64,
}

impl SmartRadioRequest {
    pub fn from_app_state(
        primary: Option<&Track>,
        queue: &[Track],
        history: &History,
        likes: &[Track],
        fallback_pool: &[Track],
        taste: &TasteProfile,
        now_unix: u64,
    ) -> Self {
        let hist_tracks: Vec<Track> = history
            .entries
            .iter()
            .take(30)
            .map(|e| e.track.clone())
            .collect();
        let seeds = select_radio_seeds(primary, &hist_tracks, likes, fallback_pool, taste, now_unix);
        let existing_queue_ids: HashSet<u64> = queue.iter().map(|t| t.id).collect();
        let recent_played_ids: HashSet<u64> = history
            .entries
            .iter()
            .take(18)
            .filter(|e| {
                e.played_at == 0
                    || now_unix <= e.played_at
                    || now_unix - e.played_at < RECENT_PLAY_WINDOW_SECS
            })
            .map(|e| e.track.id)
            .collect();
        let excluded_song_signatures = collect_excluded_song_signatures(
            &seeds,
            primary,
            queue.iter(),
            hist_tracks.iter().take(MAX_EXCLUDED_HISTORY_SIGNATURES),
        );
        let primary_seed_is_derivative = primary
            .map(|t| is_cover_or_derivative(&t.title))
            .or_else(|| {
                seeds
                    .first()
                    .filter(|s| !s.title.is_empty())
                    .map(|s| is_cover_or_derivative(&s.title))
            })
            .unwrap_or(false);
        let median_duration_ms =
            compute_session_median_duration_ms(primary, &hist_tracks, taste, now_unix);
        let last_artist_key = primary.and_then(effective_artist_key);
        Self {
            seeds,
            taste: taste.clone(),
            existing_queue_ids,
            recent_played_ids,
            excluded_song_signatures,
            primary_seed_is_derivative,
            median_duration_ms,
            last_artist_key,
            batch_size: DEFAULT_SMART_BATCH_SIZE,
            now_unix,
        }
    }
}

#[derive(Debug, Clone)]
struct CandidateAcc {
    track: Track,
    artist_key: Option<u64>,
    song_sig: String,
    seed_rank_sum: f32,
    seed_mask: u8,
    seed_hits: u32,
    from_automix: bool,
}

#[derive(Debug, Clone)]
struct ScoredCandidate {
    track: Track,
    artist_key: Option<u64>,
    song_sig: String,
    total_score: f32,
    discovery_score: f32,
    is_discovery_artist: bool,
}

/// Spotify-style 3-pillar candidate re-ranker + strict canonical anti-cover deduplicator
/// + 80/20 exploit/explore selector + artist spacing.
pub fn rank_smart_radio_candidates(
    seed_batches: &[(RadioSeed, Vec<Track>)],
    req: &SmartRadioRequest,
) -> Vec<Track> {
    let target = req.batch_size.max(1);
    let seed_ids: HashSet<u64> = req.seeds.iter().map(|s| s.track_id).collect();

    // Build strict excluded canonical song signature set from queue + last 25 history + all seeds.
    let mut seen_song_signatures: HashSet<String> = req.excluded_song_signatures.clone();
    for s in req.seeds.iter().chain(seed_batches.iter().map(|(s, _)| s)) {
        if !s.title.is_empty() {
            let sig = canonical_song_signature(&s.title, &s.artist);
            if !sig.is_empty() {
                seen_song_signatures.insert(sig);
            }
        }
    }

    let seed_is_derivative = req.primary_seed_is_derivative
        || req
            .seeds
            .first()
            .is_some_and(|s| !s.title.is_empty() && is_cover_or_derivative(&s.title));

    // 1. Merge candidates across seeds and track collaborative co-occurrence.
    let mut merged: HashMap<u64, CandidateAcc> = HashMap::new();
    let mut order_ids: Vec<u64> = Vec::new();
    for (seed_idx, (seed, tracks)) in seed_batches.iter().take(8).enumerate() {
        let bit = 1u8 << seed_idx;
        let is_automix = seed.kind == SeedKind::AutomixCurator;
        let anchor_bonus = match seed.kind {
            SeedKind::PrimaryAnchor => 0.08,
            SeedKind::AutomixCurator => 0.35,
            SeedKind::RecentSession => 0.03,
            SeedKind::AffinityFavorite => 0.0,
        };
        let weight = seed.weight.max(0.1);
        for (rank_idx, t) in tracks.iter().enumerate() {
            if t.id == 0 || req.existing_queue_ids.contains(&t.id) || seed_ids.contains(&t.id) {
                continue;
            }
            let cand_sig = canonical_song_signature(&t.title, &t.artist);
            if !cand_sig.is_empty() && seen_song_signatures.contains(&cand_sig) {
                continue;
            }
            let pos_score = weight / (1.0 + (rank_idx as f32) * 0.08) + anchor_bonus;
            let entry = merged.entry(t.id).or_insert_with(|| {
                order_ids.push(t.id);
                CandidateAcc {
                    track: t.clone(),
                    artist_key: effective_artist_key(t),
                    song_sig: cand_sig,
                    seed_rank_sum: 0.0,
                    seed_mask: 0,
                    seed_hits: 0,
                    from_automix: false,
                }
            });
            if entry.track.is_go_plus && !t.is_go_plus {
                entry.track = t.clone();
            }
            entry.seed_rank_sum += pos_score;
            if is_automix {
                entry.from_automix = true;
            }
            if (entry.seed_mask & bit) == 0 {
                entry.seed_mask |= bit;
                entry.seed_hits += 1;
            }
        }
    }

    if merged.is_empty() {
        return Vec::new();
    }

    // 2. Soft exclusions (recent plays, fast-skip cooldown, Go+ previews) with tiny-pool safety fallback.
    let all_accs: Vec<CandidateAcc> = order_ids
        .into_iter()
        .filter_map(|id| merged.remove(&id))
        .collect();

    let is_skip_cd = |c: &CandidateAcc| req.taste.is_on_skip_cooldown(c.track.id, req.now_unix);
    let is_recent = |c: &CandidateAcc| {
        req.recent_played_ids.contains(&c.track.id)
            || req
                .taste
                .was_played_recently(c.track.id, req.now_unix, RECENT_PLAY_WINDOW_SECS)
    };

    let strict_clean: Vec<CandidateAcc> = all_accs
        .iter()
        .filter(|c| !is_skip_cd(c) && !is_recent(c))
        .cloned()
        .collect();

    let working: Vec<CandidateAcc> = if strict_clean.len() >= 4 {
        strict_clean
    } else {
        let no_skip: Vec<CandidateAcc> = all_accs
            .iter()
            .filter(|c| !is_skip_cd(c))
            .cloned()
            .collect();
        if !no_skip.is_empty() {
            no_skip
        } else {
            all_accs
        }
    };

    // Drop Go+ 30s preview stubs whenever enough full playable candidates exist; otherwise keep
    // them heavily penalized so full playable tracks always play first.
    let playable_count = working.iter().filter(|c| !c.track.is_go_plus).count();
    let filtered: Vec<CandidateAcc> = if playable_count >= target.min(4) && playable_count > 0 {
        working.into_iter().filter(|c| !c.track.is_go_plus).collect()
    } else {
        working
    };

    // 3. Score candidates across the 3 Spotify-style pillars + anti-cover derivative penalty.
    let mut scored: Vec<ScoredCandidate> = filtered
        .into_iter()
        .map(|acc| {
            // YouTube Music Automix curated picks receive `co_occurrence >= 2` equivalent weight
            // (and even stronger boost when corroborated by SoundCloud `/related`).
            let effective_hits = if acc.from_automix {
                acc.seed_hits.saturating_add(1).max(2)
            } else {
                acc.seed_hits
            };
            let co_occurrence_bonus = if effective_hits >= 2 {
                2.6 * ((effective_hits - 1) as f32)
            } else {
                0.0
            };

            let artist_aff = acc
                .artist_key
                .map(|ak| req.taste.artist_affinity(ak, req.now_unix))
                .unwrap_or(0.0);
            let artist_delta = if artist_aff >= 0.0 {
                (artist_aff * 0.65).min(3.5)
            } else {
                (artist_aff * 1.40).max(-8.0)
            };

            let trk_aff = req.taste.track_score(acc.track.id, req.now_unix);
            let track_delta = if trk_aff >= 0.0 {
                (trk_aff * 0.45).min(2.0)
            } else {
                (trk_aff * 1.25).max(-6.0)
            } + if acc.track.liked { 0.85 } else { 0.0 };

            let token_delta = req.taste.title_token_bonus(&acc.track.title, req.now_unix);
            let duration_delta = req
                .median_duration_ms
                .map(|med| duration_coherence_delta(acc.track.duration_ms, med))
                .unwrap_or(0.0);
            let preview_penalty = if acc.track.is_go_plus { -10.0 } else { 0.0 };
            let cover_penalty = if !seed_is_derivative && is_cover_or_derivative(&acc.track.title) {
                COVER_DERIVATIVE_PENALTY
            } else {
                0.0
            };

            let total_score = acc.seed_rank_sum
                + co_occurrence_bonus
                + artist_delta
                + track_delta
                + token_delta
                + duration_delta
                + preview_penalty
                + cover_penalty;

            let play_count = req.taste.artist_play_count_for_track(&acc.track);
            let is_discovery_artist = play_count == 0
                && !acc.track.liked
                && artist_aff >= -0.01
                && !acc.track.is_go_plus;
            let discovery_score = co_occurrence_bonus * 1.5
                + acc.seed_rank_sum
                + duration_delta
                + token_delta * 0.5
                + cover_penalty;

            ScoredCandidate {
                track: acc.track,
                artist_key: acc.artist_key,
                song_sig: acc.song_sig,
                total_score,
                discovery_score,
                is_discovery_artist,
            }
        })
        .collect();

    scored.sort_by(|a, b| {
        b.total_score
            .total_cmp(&a.total_score)
            .then_with(|| a.track.id.cmp(&b.track.id))
    });

    let batch_cap = target.min(scored.len());
    if batch_cap == 0 {
        return Vec::new();
    }

    // 4. 80% Exploitation / 20% Exploration split with per-artist diversity & strict song uniqueness.
    let explore_quota = if batch_cap >= 5 {
        ((batch_cap as f32) * 0.20).round().max(1.0) as usize
    } else {
        0
    };
    let exploit_quota = batch_cap.saturating_sub(explore_quota);
    // Cap each artist to <= 2 tracks in a normal batch (never > ceil(batch_cap / 2)).
    let max_per_artist = if batch_cap >= 6 { 2usize } else { 1usize };

    let mut chosen_ids: HashSet<u64> = HashSet::with_capacity(batch_cap);
    let mut artist_counts: HashMap<u64, usize> = HashMap::new();
    let mut exploit_picks: Vec<ScoredCandidate> = Vec::with_capacity(exploit_quota);
    let mut explore_picks: Vec<ScoredCandidate> = Vec::with_capacity(explore_quota);

    for cand in &scored {
        if exploit_picks.len() >= exploit_quota {
            break;
        }
        if !cand.song_sig.is_empty() && seen_song_signatures.contains(&cand.song_sig) {
            continue;
        }
        if let Some(ak) = cand.artist_key {
            if artist_counts.get(&ak).copied().unwrap_or(0) >= max_per_artist {
                continue;
            }
            *artist_counts.entry(ak).or_insert(0) += 1;
        }
        if !cand.song_sig.is_empty() {
            seen_song_signatures.insert(cand.song_sig.clone());
        }
        chosen_ids.insert(cand.track.id);
        exploit_picks.push(cand.clone());
    }

    if explore_quota > 0 {
        let mut discovery_pool: Vec<&ScoredCandidate> = scored
            .iter()
            .filter(|c| !chosen_ids.contains(&c.track.id) && c.is_discovery_artist)
            .collect();
        discovery_pool.sort_by(|a, b| {
            b.discovery_score
                .total_cmp(&a.discovery_score)
                .then_with(|| a.track.id.cmp(&b.track.id))
        });

        for cand in discovery_pool {
            if explore_picks.len() >= explore_quota {
                break;
            }
            if !cand.song_sig.is_empty() && seen_song_signatures.contains(&cand.song_sig) {
                continue;
            }
            if let Some(ak) = cand.artist_key {
                if artist_counts.get(&ak).copied().unwrap_or(0) >= max_per_artist {
                    continue;
                }
                *artist_counts.entry(ak).or_insert(0) += 1;
            }
            if !cand.song_sig.is_empty() {
                seen_song_signatures.insert(cand.song_sig.clone());
            }
            chosen_ids.insert(cand.track.id);
            explore_picks.push(cand.clone());
        }
    }

    // Backfill any unfilled slots (never relaxing `seen_song_signatures` so duplicate songs/covers never enter!).
    for relax_artist_cap in [false, true] {
        if exploit_picks.len() + explore_picks.len() >= batch_cap {
            break;
        }
        for cand in &scored {
            if exploit_picks.len() + explore_picks.len() >= batch_cap {
                break;
            }
            if chosen_ids.contains(&cand.track.id) {
                continue;
            }
            if !cand.song_sig.is_empty() && seen_song_signatures.contains(&cand.song_sig) {
                continue;
            }
            if !relax_artist_cap {
                if let Some(ak) = cand.artist_key {
                    if artist_counts.get(&ak).copied().unwrap_or(0) >= max_per_artist {
                        continue;
                    }
                    *artist_counts.entry(ak).or_insert(0) += 1;
                }
            }
            if !cand.song_sig.is_empty() {
                seen_song_signatures.insert(cand.song_sig.clone());
            }
            chosen_ids.insert(cand.track.id);
            exploit_picks.push(cand.clone());
        }
    }

    // 5. Interleave 80/20 and enforce strict artist spacing (no back-to-back same artist!).
    interleave_and_space_artists(exploit_picks, explore_picks, req.last_artist_key)
}

fn interleave_and_space_artists(
    exploit: Vec<ScoredCandidate>,
    explore: Vec<ScoredCandidate>,
    initial_prev_artist: Option<u64>,
) -> Vec<Track> {
    let total = exploit.len() + explore.len();
    if total == 0 {
        return Vec::new();
    }

    let mut rem_counts: HashMap<u64, usize> = HashMap::new();
    for c in exploit.iter().chain(explore.iter()) {
        if let Some(ak) = c.artist_key {
            *rem_counts.entry(ak).or_insert(0) += 1;
        }
    }

    let mut exploit_q: VecDeque<ScoredCandidate> = exploit.into();
    let mut explore_q: VecDeque<ScoredCandidate> = explore.into();
    let mut out: Vec<(Track, Option<u64>)> = Vec::with_capacity(total);
    let mut prev_artist = initial_prev_artist;

    for slot in 0..total {
        let remaining_total = total - slot;
        // Pigeonhole safety invariant: if any non-clashing artist has `count * 2 > remaining_total`,
        // schedule that artist now so it can never be forced adjacent at the tail.
        let urgent_artist = rem_counts
            .iter()
            .filter(|(&ak, &cnt)| Some(ak) != prev_artist && cnt * 2 > remaining_total)
            .max_by_key(|(_, &cnt)| cnt)
            .map(|(&ak, _)| ak);

        let prefer_explore = slot % 5 == 3;
        let picked = if let Some(urgent_ak) = urgent_artist {
            pop_matching_artist(&mut exploit_q, urgent_ak)
                .or_else(|| pop_matching_artist(&mut explore_q, urgent_ak))
        } else if prefer_explore {
            pop_non_clashing(&mut explore_q, prev_artist)
                .or_else(|| pop_non_clashing(&mut exploit_q, prev_artist))
        } else {
            pop_non_clashing(&mut exploit_q, prev_artist)
                .or_else(|| pop_non_clashing(&mut explore_q, prev_artist))
        }
        .or_else(|| {
            if prefer_explore {
                explore_q.pop_front().or_else(|| exploit_q.pop_front())
            } else {
                exploit_q.pop_front().or_else(|| explore_q.pop_front())
            }
        });

        let Some(chosen) = picked else {
            break;
        };
        if let Some(ak) = chosen.artist_key {
            if let Some(c) = rem_counts.get_mut(&ak) {
                *c = c.saturating_sub(1);
            }
        }
        prev_artist = chosen.artist_key;
        out.push((chosen.track, chosen.artist_key));
    }

    // Final swap pass in case an extreme single-artist majority caused any clash that can be repaired.
    repair_adjacent_artists(&mut out, initial_prev_artist);
    out.into_iter().map(|(t, _)| t).collect()
}

fn pop_matching_artist(
    q: &mut VecDeque<ScoredCandidate>,
    target_artist: u64,
) -> Option<ScoredCandidate> {
    let idx = q.iter().position(|c| c.artist_key == Some(target_artist))?;
    q.remove(idx)
}

fn pop_non_clashing(
    q: &mut VecDeque<ScoredCandidate>,
    prev_artist: Option<u64>,
) -> Option<ScoredCandidate> {
    let idx = q.iter().position(|c| match (prev_artist, c.artist_key) {
        (Some(p), Some(ak)) => p != ak,
        _ => true,
    })?;
    q.remove(idx)
}

fn artists_clash(a: Option<u64>, b: Option<u64>) -> bool {
    matches!((a, b), (Some(x), Some(y)) if x == y)
}

fn repair_adjacent_artists(out: &mut [(Track, Option<u64>)], initial_prev: Option<u64>) {
    let n = out.len();
    for i in 0..n {
        let left_i = if i == 0 { initial_prev } else { out[i - 1].1 };
        if !artists_clash(left_i, out[i].1) {
            continue;
        }
        let cand_ak = out[i].1;
        for j in 0..n {
            if j == i || j + 1 == i || i + 1 == j {
                continue;
            }
            let target_ak = out[j].1;
            if artists_clash(left_i, target_ak) {
                continue;
            }
            if i + 1 < n && artists_clash(target_ak, out[i + 1].1) {
                continue;
            }
            let left_j = if j == 0 { initial_prev } else { out[j - 1].1 };
            if artists_clash(left_j, cand_ak) {
                continue;
            }
            if j + 1 < n && artists_clash(cand_ak, out[j + 1].1) {
                continue;
            }
            out.swap(i, j);
            break;
        }
    }
}

/// Re-applies queue & canonical song-signature deduplication while preserving artist spacing.
pub fn filter_fresh_preserving_spacing(
    ranked: Vec<Track>,
    existing_ids: &HashSet<u64>,
    prev_artist: Option<u64>,
) -> Vec<Track> {
    let mut seen_ids = HashSet::new();
    let mut seen_sigs = HashSet::new();
    let mut pairs: Vec<(Track, Option<u64>)> = ranked
        .into_iter()
        .filter(|t| {
            if existing_ids.contains(&t.id) || !seen_ids.insert(t.id) {
                return false;
            }
            let sig = canonical_song_signature(&t.title, &t.artist);
            sig.is_empty() || seen_sigs.insert(sig)
        })
        .map(|t| {
            let ak = effective_artist_key(&t);
            (t, ak)
        })
        .collect();
    repair_adjacent_artists(&mut pairs, prev_artist);
    pairs.into_iter().map(|(t, _)| t).collect()
}

/// A single song recommendation parsed from YouTube Music InnerTube `/youtubei/v1/next` (`RDAMVM`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YtmAutomixTrack {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
}

static YTM_SEED_LIST_CACHE: OnceLock<Mutex<LruCache<String, Vec<YtmAutomixTrack>>>> =
    OnceLock::new();

fn ytm_seed_list_cache() -> &'static Mutex<LruCache<String, Vec<YtmAutomixTrack>>> {
    YTM_SEED_LIST_CACHE.get_or_init(|| {
        Mutex::new(LruCache::new(
            NonZeroUsize::new(YTM_SEED_LIST_CACHE_CAP).expect("non-zero YTM_SEED_LIST_CACHE_CAP"),
        ))
    })
}

#[inline]
fn automix_derivative_mask(title: &str, allow_derivative: bool) -> u16 {
    if !allow_derivative {
        0
    } else {
        let m = requested_derivative_mask(title);
        if m != 0 {
            m
        } else {
            DERIVATIVE_MASK_ANY
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn ytm_resolve_cache_key(title: &str, artist: &str, allow_derivative: bool) -> String {
    unified_canonical_cache_key(title, artist, automix_derivative_mask(title, allow_derivative))
}

pub(crate) fn get_cached_automix_item(
    item: &YtmAutomixTrack,
    allow_derivative: bool,
) -> Option<Track> {
    let mask = automix_derivative_mask(&item.title, allow_derivative);
    let vid = (!item.video_id.trim().is_empty()).then_some(item.video_id.trim());
    unified_track_cache_get(vid, &item.title, &item.artist, mask)
}

pub(crate) fn put_cached_automix_item(
    item: &YtmAutomixTrack,
    allow_derivative: bool,
    track: Track,
) {
    let mask = automix_derivative_mask(&item.title, allow_derivative);
    let vid = (!item.video_id.trim().is_empty()).then_some(item.video_id.trim());
    unified_track_cache_put(vid, &item.title, &item.artist, mask, track);
}

fn is_valid_yt_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn extract_yt_text(node: Option<&serde_json::Value>) -> String {
    let Some(v) = node else {
        return String::new();
    };
    if let Some(simple) = v.get("simpleText").and_then(serde_json::Value::as_str) {
        return simple.trim().nfc().collect();
    }
    if let Some(runs) = v.get("runs").and_then(serde_json::Value::as_array) {
        let mut raw = String::new();
        for run in runs {
            if let Some(t) = run.get("text").and_then(serde_json::Value::as_str) {
                raw.push_str(t);
            }
        }
        return raw.trim().nfc().collect();
    }
    String::new()
}

fn parse_ytm_duration_parts(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut acc_secs = 0u64;
    let mut parts = 0usize;
    for part in trimmed.split(':') {
        let val: u64 = part.trim().parse().ok()?;
        acc_secs = acc_secs.checked_mul(60)?.checked_add(val)?;
        parts += 1;
    }
    (parts >= 2).then_some(acc_secs.saturating_mul(1_000))
}

pub(crate) fn parse_ytm_duration_ms(raw: &str) -> u64 {
    parse_ytm_duration_parts(raw).unwrap_or(0)
}

fn find_watch_video_id_in_runs(node: Option<&serde_json::Value>) -> Option<String> {
    let runs = node?.get("runs")?.as_array()?;
    for run in runs {
        if let Some(vid) = run
            .pointer("/navigationEndpoint/watchEndpoint/videoId")
            .and_then(serde_json::Value::as_str)
            .filter(|id| is_valid_yt_video_id(id))
        {
            return Some(vid.to_string());
        }
    }
    None
}

fn collect_video_ids_recursive(
    node: &serde_json::Value,
    depth: usize,
    out: &mut Vec<String>,
) {
    if depth > 14 || out.len() >= 8 {
        return;
    }
    match node {
        serde_json::Value::Object(map) => {
            if let Some(vid) = map
                .get("videoId")
                .and_then(serde_json::Value::as_str)
                .filter(|id| is_valid_yt_video_id(id))
            {
                let owned = vid.to_string();
                if !out.contains(&owned) {
                    out.push(owned);
                }
            }
            for child in map.values() {
                collect_video_ids_recursive(child, depth + 1, out);
                if out.len() >= 8 {
                    break;
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for child in arr.iter().take(16) {
                collect_video_ids_recursive(child, depth + 1, out);
                if out.len() >= 8 {
                    break;
                }
            }
        }
        _ => {}
    }
}

/// Extracts the best seed `videoId` from a YouTube Music `/youtubei/v1/search` JSON response,
/// preferring official non-cover Songs matching `anchor_sig`.
pub fn parse_ytm_search_seed_video_id(
    root: &serde_json::Value,
    anchor_sig: &str,
    allow_derivative: bool,
) -> Option<String> {
    let mut candidates: Vec<(String, String)> = Vec::new();

    let mut section_lists: Vec<&Vec<serde_json::Value>> = Vec::new();
    if let Some(tabs) = root
        .pointer("/contents/tabbedSearchResultsRenderer/tabs")
        .and_then(serde_json::Value::as_array)
    {
        for tab in tabs {
            if let Some(arr) = tab
                .pointer("/tabRenderer/content/sectionListRenderer/contents")
                .and_then(serde_json::Value::as_array)
            {
                section_lists.push(arr);
            }
        }
    }
    if let Some(arr) = root
        .pointer("/contents/sectionListRenderer/contents")
        .and_then(serde_json::Value::as_array)
    {
        section_lists.push(arr);
    }

    for sections in section_lists {
        for sec in sections {
            if let Some(card) = sec.get("musicCardShelfRenderer") {
                let title = extract_yt_text(card.get("title"));
                let vid = find_watch_video_id_in_runs(card.get("title"))
                    .or_else(|| {
                        card.pointer("/onTap/watchEndpoint/videoId")
                            .and_then(serde_json::Value::as_str)
                            .filter(|id| is_valid_yt_video_id(id))
                            .map(str::to_string)
                    })
                    .or_else(|| {
                        card.get("buttons")
                            .and_then(serde_json::Value::as_array)
                            .and_then(|btns| {
                                btns.iter().find_map(|b| {
                                    b.pointer("/buttonRenderer/command/watchEndpoint/videoId")
                                        .and_then(serde_json::Value::as_str)
                                        .filter(|id| is_valid_yt_video_id(id))
                                        .map(str::to_string)
                                })
                            })
                    });
                if let Some(v) = vid {
                    candidates.push((v, title));
                }
            }
            if let Some(items) = sec
                .pointer("/musicShelfRenderer/contents")
                .and_then(serde_json::Value::as_array)
            {
                for item in items.iter().take(10) {
                    let Some(r) = item.get("musicResponsiveListItemRenderer") else {
                        continue;
                    };
                    let col0_text = r
                        .get("flexColumns")
                        .and_then(serde_json::Value::as_array)
                        .and_then(|cols| cols.first())
                        .and_then(|c| {
                            c.pointer("/musicResponsiveListItemFlexColumnRenderer/text")
                        });
                    let title = extract_yt_text(col0_text);
                    let vid = r
                        .pointer("/playlistItemData/videoId")
                        .and_then(serde_json::Value::as_str)
                        .filter(|id| is_valid_yt_video_id(id))
                        .map(str::to_string)
                        .or_else(|| find_watch_video_id_in_runs(col0_text))
                        .or_else(|| {
                            r.pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId")
                                .and_then(serde_json::Value::as_str)
                                .filter(|id| is_valid_yt_video_id(id))
                                .map(str::to_string)
                        });
                    if let Some(v) = vid {
                        candidates.push((v, title));
                    }
                }
            }
        }
    }

    let anchor_folded = fold_ascii_alnum(anchor_sig);
    if !anchor_folded.is_empty() {
        for (vid, title) in &candidates {
            if !allow_derivative && is_cover_or_derivative(title) {
                continue;
            }
            let cand_sig = canonical_song_signature(title, "");
            if cand_sig == anchor_sig || fold_ascii_alnum(&cand_sig) == anchor_folded {
                return Some(vid.clone());
            }
        }
    }
    for (vid, title) in &candidates {
        if allow_derivative || !is_cover_or_derivative(title) {
            return Some(vid.clone());
        }
    }
    if let Some((vid, _)) = candidates.first() {
        return Some(vid.clone());
    }

    let mut fallback_ids = Vec::new();
    collect_video_ids_recursive(root, 0, &mut fallback_ids);
    fallback_ids.into_iter().next()
}

fn find_playlist_panel_contents(root: &serde_json::Value) -> Option<&Vec<serde_json::Value>> {
    if let Some(tabs) = root
        .pointer("/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs")
        .and_then(serde_json::Value::as_array)
    {
        for tab in tabs {
            if let Some(arr) = tab
                .pointer("/tabRenderer/content/musicQueueRenderer/content/playlistPanelRenderer/contents")
                .and_then(serde_json::Value::as_array)
            {
                return Some(arr);
            }
        }
    }
    root.pointer("/contents/singleColumnMusicWatchNextResultsRenderer/playlist/playlistPanelRenderer/contents")
        .and_then(serde_json::Value::as_array)
        .or_else(|| {
            root.pointer("/continuationContents/playlistPanelContinuation/contents")
                .and_then(serde_json::Value::as_array)
        })
        .or_else(|| {
            root.pointer("/playlistPanelRenderer/contents")
                .and_then(serde_json::Value::as_array)
        })
}

fn extract_raw_ytm_panel_items(root: &serde_json::Value) -> Vec<YtmAutomixTrack> {
    let Some(items) = find_playlist_panel_contents(root) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len().min(MAX_RAW_YTM_PANEL_ITEMS));
    let mut seen_vids = HashSet::new();
    for entry in items.iter().take(36) {
        if out.len() >= MAX_RAW_YTM_PANEL_ITEMS {
            break;
        }
        let renderer = entry.get("playlistPanelVideoRenderer").or_else(|| {
            entry.pointer("/playlistPanelVideoWrapperRenderer/primaryRenderer/playlistPanelVideoRenderer")
        });
        let Some(v) = renderer else {
            continue;
        };
        let Some(vid) = v
            .get("videoId")
            .and_then(serde_json::Value::as_str)
            .filter(|id| is_valid_yt_video_id(id))
        else {
            continue;
        };
        if !seen_vids.insert(vid.to_string()) {
            continue;
        }
        let title = extract_yt_text(v.get("title"));
        if title.is_empty() {
            continue;
        }
        let mut artist = extract_yt_text(v.get("shortBylineText"));
        if artist.is_empty() {
            let long_by = extract_yt_text(v.get("longBylineText"));
            artist = long_by
                .split(" • ")
                .next()
                .unwrap_or("")
                .split(" · ")
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
        }
        let duration_ms = parse_ytm_duration_ms(&extract_yt_text(v.get("lengthText")));
        out.push(YtmAutomixTrack {
            video_id: vid.to_string(),
            title,
            artist,
            duration_ms,
        });
    }
    out
}

fn filter_diverse_ytm_automix(
    items: &[YtmAutomixTrack],
    excluded_sigs: &HashSet<String>,
    anchor_artist: &str,
    allow_derivative: bool,
    limit: usize,
) -> Vec<YtmAutomixTrack> {
    if limit == 0 || items.is_empty() {
        return Vec::new();
    }
    let anchor_parts = extract_artist_collaborators(anchor_artist);
    let mut seen_sigs: HashSet<String> = HashSet::with_capacity(items.len());
    let mut seen_artists: HashSet<String> = HashSet::with_capacity(items.len());
    let mut diverse: Vec<YtmAutomixTrack> = Vec::with_capacity(limit);
    let mut overflow: Vec<YtmAutomixTrack> = Vec::new();

    for item in items {
        if item.duration_ms > 0 && !(45_000..=900_000).contains(&item.duration_ms) {
            continue;
        }
        if !allow_derivative && is_cover_or_derivative(&item.title) {
            continue;
        }
        let sig = canonical_song_signature(&item.title, &item.artist);
        if sig.is_empty() || excluded_sigs.contains(&sig) || !seen_sigs.insert(sig) {
            continue;
        }
        let is_anchor_artist = segment_matches_artist(&item.artist, &anchor_parts);
        let primary_art = extract_artist_collaborators(&item.artist)
            .into_iter()
            .next()
            .unwrap_or_default();
        let fresh_artist = primary_art.is_empty() || seen_artists.insert(primary_art);
        if !is_anchor_artist && fresh_artist {
            diverse.push(item.clone());
            if diverse.len() >= limit {
                return diverse;
            }
        } else {
            overflow.push(item.clone());
        }
    }

    for extra in overflow {
        if diverse.len() >= limit {
            break;
        }
        diverse.push(extra);
    }
    diverse
}

/// Parses up to `limit` diverse, non-cover Automix recommendations from YouTube Music `/youtubei/v1/next`,
/// filtering out any song whose `canonical_song_signature` matches `excluded_sigs` (anchor/queue/history).
#[cfg_attr(not(test), allow(dead_code))]
pub fn parse_ytm_automix_tracks(
    root: &serde_json::Value,
    excluded_sigs: &HashSet<String>,
    anchor_artist: &str,
    allow_derivative: bool,
    limit: usize,
) -> Vec<YtmAutomixTrack> {
    let raw = extract_raw_ytm_panel_items(root);
    filter_diverse_ytm_automix(&raw, excluded_sigs, anchor_artist, allow_derivative, limit)
}

fn word_token_jaccard(a: &str, b: &str) -> f32 {
    let wa: Vec<&str> = a.split_whitespace().collect();
    let wb: Vec<&str> = b.split_whitespace().collect();
    if wa.len() < 2 || wb.len() < 2 {
        return 0.0;
    }
    let mut inter = 0usize;
    let mut union_cnt = wa.len();
    for w in &wb {
        if wa.contains(w) {
            inter += 1;
        } else {
            union_cnt += 1;
        }
    }
    if union_cnt == 0 {
        0.0
    } else {
        (inter as f32) / (union_cnt as f32)
    }
}

/// Selects the highest-confidence full-length, non-Go+, non-cover SoundCloud `Track` matching a
/// YouTube Music Automix song recommendation.
pub fn pick_best_soundcloud_match(
    candidates: &[Track],
    target: &YtmAutomixTrack,
    allow_derivative: bool,
) -> Option<Track> {
    let target_sig = canonical_song_signature(&target.title, &target.artist);
    let target_folded = fold_ascii_alnum(&target_sig);
    if target_folded.is_empty() {
        return None;
    }
    let target_artists = extract_artist_collaborators(&target.artist);
    let mut best: Option<(f32, Track)> = None;

    for (idx, t) in candidates.iter().enumerate() {
        if t.id == 0 || t.is_go_plus {
            continue;
        }
        if t.duration_ms < 55_000 || (target.duration_ms <= 500_000 && t.duration_ms > 660_000) {
            continue;
        }
        if target.duration_ms >= 55_000 && t.duration_ms.abs_diff(target.duration_ms) > 75_000 {
            continue;
        }
        if !allow_derivative && is_cover_or_derivative(&t.title) {
            continue;
        }

        let cand_sig = canonical_song_signature(&t.title, &t.artist);
        let cand_folded = fold_ascii_alnum(&cand_sig);
        let title_score = if !cand_sig.is_empty() && cand_sig == target_sig {
            4.5
        } else if !cand_folded.is_empty() && cand_folded == target_folded {
            3.8
        } else {
            let jac = word_token_jaccard(&cand_folded, &target_folded);
            if jac >= 0.80 {
                2.4
            } else {
                continue;
            }
        };

        let art_match = segment_matches_artist(&t.artist, &target_artists)
            || segment_matches_artist(&t.title, &target_artists);
        let dur_diff = (target.duration_ms >= 55_000)
            .then(|| t.duration_ms.abs_diff(target.duration_ms));

        if !art_match && !dur_diff.is_some_and(|d| d <= 22_000) {
            continue;
        }

        let art_bonus = if art_match { 3.5 } else { 0.0 };
        let dur_bonus = match dur_diff {
            Some(d) if d <= 6_000 => 2.5,
            Some(d) if d <= 18_000 => 1.6,
            Some(d) if d <= 40_000 => 0.6,
            _ => 0.0,
        };
        let rank_bonus = 0.8 / (1.0 + (idx as f32) * 0.2);
        let score = title_score + art_bonus + dur_bonus + rank_bonus;

        if best.as_ref().is_none_or(|(best_sc, _)| score > *best_sc) {
            best = Some((score, t.clone()));
        }
    }

    best.map(|(_, tr)| tr)
}

fn build_ytm_anchor_query(title: &str, artist: &str) -> String {
    let clean_title = strip_alphabetic_hashtags(&strip_raw_brackets_simple(title));
    let title_trimmed = clean_title.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean_artist = strip_raw_brackets_simple(artist);
    let artist_trimmed = clean_artist
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if artist_trimmed.is_empty()
        || artist_trimmed.eq_ignore_ascii_case("unknown artist")
        || segment_matches_artist(&title_trimmed, &extract_artist_collaborators(&artist_trimmed))
    {
        title_trimmed
    } else if title_trimmed.is_empty() {
        artist_trimmed
    } else {
        format!("{title_trimmed} {artist_trimmed}")
    }
}

fn build_sc_resolve_query(item: &YtmAutomixTrack) -> String {
    let clean_title = strip_inline_feat_and_prod(&strip_raw_brackets_simple(&item.title));
    let title_part = if clean_title.trim().is_empty() {
        item.title.trim().to_string()
    } else {
        clean_title
    };
    let primary_artist = item
        .artist
        .split(['&', ',', ';', '/'])
        .next()
        .unwrap_or("")
        .split(" và ")
        .next()
        .unwrap_or("")
        .trim();
    if primary_artist.is_empty() {
        title_part
    } else {
        format!("{title_part} {primary_artist}")
    }
}

impl SoundCloudClient {
    async fn post_automix_innertube(
        &self,
        url: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        self.post_innertube_slim_json(url, YTM_ORIGIN, true, body)
            .await
    }

    async fn fetch_ytm_automix_raw(
        &self,
        anchor_title: &str,
        anchor_artist: &str,
        anchor_sig: &str,
        allow_derivative: bool,
    ) -> Option<Vec<YtmAutomixTrack>> {
        let seed_cache_key = format!(
            "{}:{}|{}",
            if allow_derivative { 'd' } else { 'o' },
            anchor_sig,
            extract_artist_collaborators(anchor_artist)
                .into_iter()
                .next()
                .unwrap_or_default()
        );
        if let Some(cached) = ytm_seed_list_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&seed_cache_key)
            .cloned()
        {
            return Some(cached);
        }

        if is_ytm_in_backoff() {
            return None;
        }

        let query = build_ytm_anchor_query(anchor_title, anchor_artist);
        if query.is_empty() {
            return None;
        }

        let ctx = serde_json::json!({
            "client": {
                "clientName": YTM_CLIENT_NAME,
                "clientVersion": YTM_CLIENT_VERSION,
                "hl": "en",
                "gl": "VN"
            }
        });
        let search_body = serde_json::json!({
            "context": ctx.clone(),
            "query": query,
        });

        let timeout_budget = Duration::from_millis(4_100);
        let raw_items = match tokio::time::timeout(timeout_budget, async {
            let search_json = self.post_automix_innertube(YTM_SEARCH_URL, &search_body).await?;
            let video_id =
                parse_ytm_search_seed_video_id(&search_json, anchor_sig, allow_derivative)
                    .ok_or_else(|| "No YTM seed videoId".to_string())?;
            let next_body = serde_json::json!({
                "context": ctx,
                "videoId": video_id,
                "playlistId": format!("RDAMVM{video_id}"),
                "isAudioOnly": true,
            });
            let next_json = self.post_automix_innertube(YTM_NEXT_URL, &next_body).await?;
            Ok::<Vec<YtmAutomixTrack>, String>(extract_raw_ytm_panel_items(&next_json))
        })
        .await
        {
            Ok(Ok(items)) => items,
            Ok(Err(_)) => return None,
            Err(_) => {
                trip_ytm_backoff();
                return None;
            }
        };

        if !raw_items.is_empty() {
            ytm_seed_list_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .put(seed_cache_key, raw_items.clone());
        }
        Some(raw_items)
    }

    async fn resolve_ytm_item_on_soundcloud(
        &self,
        item: &YtmAutomixTrack,
        allow_derivative: bool,
    ) -> Option<Track> {
        if let Some(hit) = get_cached_automix_item(item, allow_derivative) {
            return Some(hit);
        }
        let query = build_sc_resolve_query(item);
        if query.is_empty() {
            return None;
        }
        let (results, _) = tokio::time::timeout(
            Duration::from_secs(YTM_AUTOMIX_TIMEOUT_SECS),
            self.search_tracks(&query, 10, 0),
        )
        .await
        .ok()?
        .ok()?;
        let matched = pick_best_soundcloud_match(&results, item, allow_derivative)?;
        put_cached_automix_item(item, allow_derivative, matched.clone());
        Some(matched)
    }

    async fn fetch_ytm_automix_soundcloud_tracks(&self, req: &SmartRadioRequest) -> Vec<Track> {
        tokio::time::timeout(
            YTM_AUTOMIX_OUTER_TIMEOUT,
            self.fetch_ytm_automix_soundcloud_tracks_inner(req),
        )
        .await
        .unwrap_or_default()
    }

    async fn fetch_ytm_automix_soundcloud_tracks_inner(
        &self,
        req: &SmartRadioRequest,
    ) -> Vec<Track> {
        let Some(anchor) = req.seeds.first().filter(|s| !s.title.trim().is_empty()) else {
            return Vec::new();
        };
        let anchor_sig = canonical_song_signature(&anchor.title, &anchor.artist);
        let allow_derivative = req.primary_seed_is_derivative || is_cover_or_derivative(&anchor.title);

        let mut excluded_sigs = req.excluded_song_signatures.clone();
        if !anchor_sig.is_empty() {
            excluded_sigs.insert(anchor_sig.clone());
        }
        for s in &req.seeds {
            if !s.title.is_empty() {
                let sig = canonical_song_signature(&s.title, &s.artist);
                if !sig.is_empty() {
                    excluded_sigs.insert(sig);
                }
            }
        }

        let Some(raw_items) = self
            .fetch_ytm_automix_raw(&anchor.title, &anchor.artist, &anchor_sig, allow_derivative)
            .await
        else {
            return Vec::new();
        };

        let candidates = filter_diverse_ytm_automix(
            &raw_items,
            &excluded_sigs,
            &anchor.artist,
            allow_derivative,
            YTM_AUTOMIX_PARSE_LIMIT,
        );
        if candidates.is_empty() {
            return Vec::new();
        }

        let seed_ids: HashSet<u64> = req.seeds.iter().map(|s| s.track_id).collect();
        let mut resolved: Vec<Track> = Vec::with_capacity(YTM_AUTOMIX_RESOLVE_LIMIT);
        let mut uncached: Vec<YtmAutomixTrack> = Vec::new();

        // Fast synchronous check against the shared 320-entry LruCache (`0` network lookups on hit!).
        for item in candidates {
            if let Some(hit) = get_cached_automix_item(&item, allow_derivative) {
                if !req.existing_queue_ids.contains(&hit.id)
                    && !seed_ids.contains(&hit.id)
                    && !resolved.iter().any(|r| r.id == hit.id)
                {
                    resolved.push(hit);
                    if resolved.len() >= YTM_AUTOMIX_RESOLVE_LIMIT {
                        return resolved;
                    }
                }
            } else {
                uncached.push(item);
            }
        }

        let needed = YTM_AUTOMIX_RESOLVE_LIMIT.saturating_sub(resolved.len());
        if needed == 0 || uncached.is_empty() {
            return resolved;
        }

        // Bounded 4-way concurrent SoundCloud resolution via shared `global_resolve_semaphore()`.
        let sem = global_resolve_semaphore();
        let to_resolve: Vec<YtmAutomixTrack> = uncached.into_iter().take(needed).collect();
        let futs = to_resolve.iter().map(|item| async move {
            let _permit = sem.acquire().await.ok()?;
            self.resolve_ytm_item_on_soundcloud(item, allow_derivative)
                .await
        });

        for tr in join_all(futs).await.into_iter().flatten() {
            if !req.existing_queue_ids.contains(&tr.id)
                && !seed_ids.contains(&tr.id)
                && !resolved.iter().any(|r| r.id == tr.id)
            {
                resolved.push(tr);
                if resolved.len() >= YTM_AUTOMIX_RESOLVE_LIMIT {
                    break;
                }
            }
        }

        resolved
    }

    /// Concurrent multi-seed SoundCloud `/tracks/{seed_id}/related` fan-out + parallel YouTube
    /// Music Automix (`RDAMVM`) official track resolution + Spotify-style anti-cover re-ranker.
    ///
    /// Gracefully succeeds even if `music.youtube.com` fails/times out or a subset of SoundCloud
    /// seeds fail.
    pub async fn fetch_smart_radio_tracks(&self, req: &SmartRadioRequest) -> Result<Vec<Track>, String> {
        if req.seeds.is_empty() {
            return Err("No seed tracks available for Smart Radio".to_string());
        }
        let seeds: Vec<RadioSeed> = req.seeds.iter().take(MAX_RADIO_SEEDS).cloned().collect();
        let sc_futs = seeds.iter().map(|s| async move {
            let res = self
                .fetch_related_tracks(s.track_id, PER_SEED_FETCH_LIMIT)
                .await;
            (s.clone(), res)
        });

        let (outcomes, automix_tracks) = tokio::join!(
            join_all(sc_futs),
            self.fetch_ytm_automix_soundcloud_tracks(req),
        );

        let mut ok_batches: Vec<(RadioSeed, Vec<Track>)> =
            Vec::with_capacity(outcomes.len() + usize::from(!automix_tracks.is_empty()));
        let mut last_err: Option<String> = None;

        if !automix_tracks.is_empty() {
            let anchor = &seeds[0];
            ok_batches.push((
                RadioSeed {
                    track_id: anchor.track_id,
                    artist_key: anchor.artist_key,
                    weight: 1.15,
                    kind: SeedKind::AutomixCurator,
                    title: anchor.title.clone(),
                    artist: anchor.artist.clone(),
                },
                automix_tracks,
            ));
        }

        for (seed, res) in outcomes {
            match res {
                Ok(tracks) => ok_batches.push((seed, tracks)),
                Err(e) => last_err = Some(e),
            }
        }

        if ok_batches.is_empty() {
            return Err(last_err.unwrap_or_else(|| "Smart Radio fetch failed".to_string()));
        }

        Ok(rank_smart_radio_candidates(&ok_batches, req))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_track(id: u64, artist_id: u64, duration_ms: u64, go_plus: bool, title: &str) -> Track {
        Track {
            id,
            urn: format!("soundcloud:tracks:{id}"),
            title: title.to_string(),
            artist: format!("Artist {artist_id}"),
            artist_id: Some(artist_id),
            artist_urn: Some(format!("soundcloud:users:{artist_id}")),
            artist_avatar_url: None,
            duration_ms,
            artwork_url: None,
            permalink_url: None,
            track_authorization: None,
            is_go_plus: go_plus,
            liked: false,
        }
    }

    #[test]
    fn fast_skip_penalizes_short_listen_vs_partial_full_and_explicit_like() {
        let mut taste = TasteProfile::default();
        let now = 1_700_000_000u64;

        // 1) Fast skip (< 20s on a 3-min track >= 45s) -> negative delta + skip cooldown
        let skipped = mk_track(10, 100, 180_000, false, "Noisy Dubstep Track");
        let out = taste.record_listen(&skipped, 8.5, false, now);
        assert_eq!(out, ListenOutcome::FastSkip);
        assert!(taste.is_on_skip_cooldown(10, now + 60));
        assert!(!taste.is_on_skip_cooldown(10, now + SKIP_COOLDOWN_BASE_SECS + 10));
        assert!(taste.artist_affinity(100, now) < -1.0);
        assert!(taste.track_score(10, now) < -1.5);

        // Short interlude (< 45s) skipped early is NOT penalized
        let interlude = mk_track(11, 101, 30_000, false, "Intro Skit");
        assert_eq!(
            taste.record_listen(&interlude, 5.0, false, now),
            ListenOutcome::NeutralShort
        );
        assert_eq!(taste.artist_affinity(101, now), 0.0);

        // 2) Partial listen (45s of 180s = 25%) -> mild positive (+0.35)
        let partial = mk_track(12, 102, 180_000, false, "Chill Lofi Beat");
        assert_eq!(
            taste.record_listen(&partial, 45.0, false, now),
            ListenOutcome::PartialListen
        );
        assert!((taste.artist_affinity(102, now) - 0.35).abs() < 0.02);

        // 3) Full completion (>= 70% OR ended_naturally) -> strong boost (+1.6)
        let completed = mk_track(13, 103, 200_000, false, "Midnight House Groove");
        assert_eq!(
            taste.record_listen(&completed, 150.0, false, now),
            ListenOutcome::FullCompletion
        );
        assert!((taste.artist_affinity(103, now) - 1.60).abs() < 0.02);
        assert_eq!(taste.track_completions(13), 1);

        // Natural AudioEnded / gapless AutoAdvanced (even if position was reset to 0) -> FullCompletion
        let gapless_done = mk_track(14, 104, 210_000, false, "Deep Ambient");
        assert_eq!(
            taste.record_listen(&gapless_done, 0.0, true, now),
            ListenOutcome::FullCompletion
        );
        assert!((taste.artist_affinity(104, now) - 1.60).abs() < 0.02);

        // 4) Explicit Like (+2.5, clears skip cooldown) and Unlike (-2.0)
        taste.record_like(Some(&skipped), 10, true, now + 10);
        assert!(!taste.is_on_skip_cooldown(10, now + 20));
        let liked_aff = taste.artist_affinity(100, now + 10);
        assert!(liked_aff > 1.0);
        taste.record_like(Some(&skipped), 10, false, now + 20);
        assert!(taste.artist_affinity(100, now + 20) < liked_aff);
    }

    #[test]
    fn time_decay_smoothly_fades_positive_and_negative_signals_toward_neutral() {
        let mut taste = TasteProfile::default();
        let t0 = 1_700_000_000u64;
        let loved = mk_track(1, 50, 180_000, false, "Loved Song");
        let hated = mk_track(2, 60, 180_000, false, "Skipped Song");
        taste.record_listen(&loved, 180.0, true, t0);
        taste.record_listen(&hated, 4.0, false, t0);

        let half_life_later = t0 + (HALF_LIFE_SECS as u64);
        assert!((taste.artist_affinity(50, half_life_later) - 0.80).abs() < 0.05);
        assert!((taste.artist_affinity(60, half_life_later) - (-0.70)).abs() < 0.05);

        let months_later = t0 + (HALF_LIFE_SECS as u64) * 5;
        assert!(taste.artist_affinity(50, months_later).abs() < 0.10);
        assert!(taste.artist_affinity(60, months_later).abs() < 0.10);
    }

    #[test]
    fn multi_seed_selection_picks_up_to_4_diverse_non_skipped_seeds_and_cold_starts() {
        let now = 1_700_000_000u64;
        let mut taste = TasteProfile::default();
        let anchor = mk_track(1, 10, 180_000, false, "Anchor");

        // Cold-start single seed fallback when history and taste are empty
        let single = select_radio_seeds(Some(&anchor), &[], &[], &[], &taste, now);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].track_id, 1);
        assert!((single[0].weight - 1.0).abs() < 1e-5);

        // Populate history: track 2 was fast-skipped (must NOT be chosen!), tracks 3 & 4 completed
        let hist_skipped = mk_track(2, 20, 180_000, false, "Bad");
        let hist_ok_a = mk_track(3, 30, 190_000, false, "Session Good A");
        let hist_ok_b = mk_track(4, 40, 200_000, false, "Session Good B");
        let fav_same_artist = mk_track(5, 10, 185_000, false, "Anchor Same Artist");
        let fav_diff_artist = mk_track(6, 60, 195_000, false, "Top Favorite Diff Artist");

        taste.record_listen(&hist_skipped, 3.0, false, now);
        taste.record_listen(&hist_ok_a, 190.0, true, now);
        taste.record_listen(&hist_ok_b, 200.0, true, now);
        taste.record_like(Some(&fav_same_artist), 5, true, now);
        taste.record_like(Some(&fav_diff_artist), 6, true, now);
        taste.record_listen(&fav_diff_artist, 195.0, true, now);

        let history = vec![
            anchor.clone(),
            hist_skipped,
            hist_ok_a,
            hist_ok_b,
        ];
        let seeds = select_radio_seeds(Some(&anchor), &history, &[], &[], &taste, now);
        let ids: Vec<u64> = seeds.iter().map(|s| s.track_id).collect();
        assert_eq!(ids.len(), 4);
        assert_eq!(ids[0], 1);
        assert!(!ids.contains(&2), "fast-skipped track must never become a seed");
        assert!(ids.contains(&3) && ids.contains(&4));
        assert!(ids.contains(&6), "affinity seed must come from a different artist than seed #1");
    }

    #[test]
    fn co_occurrence_bonus_and_skip_cooldown_and_duration_coherence_rank_correctly() {
        let now = 1_700_000_000u64;
        let mut taste = TasteProfile::default();

        // Candidate 99 was fast-skipped -> on cooldown
        let cd_track = mk_track(99, 900, 190_000, false, "Skipped Candidate");
        taste.record_listen(&cd_track, 4.0, false, now - 60);

        let s1 = RadioSeed {
            track_id: 1,
            artist_key: Some(10),
            weight: 1.0,
            kind: SeedKind::PrimaryAnchor,
            title: "Seed One".to_string(),
            artist: "Artist 10".to_string(),
        };
        let s2 = RadioSeed {
            track_id: 2,
            artist_key: Some(20),
            weight: 0.75,
            kind: SeedKind::RecentSession,
            title: "Seed Two".to_string(),
            artist: "Artist 20".to_string(),
        };
        let s3 = RadioSeed {
            track_id: 3,
            artist_key: Some(30),
            weight: 0.60,
            kind: SeedKind::AffinityFavorite,
            title: "Seed Three".to_string(),
            artist: "Artist 30".to_string(),
        };

        // Track 500 appears in ALL 3 seeds (co-occurrence!).
        // Track 501 appears only at rank #0 of seed 1.
        // Track 502 is a 90-minute DJ set (5_400_000 ms) during a 3.2-min session.
        // Track 503 is a Go+ 30s preview stub.
        // Track 504 is already in the queue.
        let co_track = mk_track(500, 50, 195_000, false, "Shared Vibe Gem");
        let single_top = mk_track(501, 51, 195_000, false, "Single Seed First");
        let dj_set_90m = mk_track(502, 52, 5_400_000, false, "90 Min Festival Mix");
        let go_plus_stub = mk_track(503, 53, 195_000, true, "Locked Go+ Stub");
        let already_queued = mk_track(504, 54, 195_000, false, "Queued Song");

        let batches = vec![
            (
                s1.clone(),
                vec![
                    already_queued,
                    cd_track,
                    go_plus_stub,
                    single_top,
                    dj_set_90m.clone(),
                    co_track.clone(),
                ],
            ),
            (s2.clone(), vec![dj_set_90m, co_track.clone()]),
            (s3.clone(), vec![co_track]),
        ];

        let req = SmartRadioRequest {
            seeds: vec![s1, s2, s3],
            taste,
            existing_queue_ids: [504u64].into_iter().collect(),
            recent_played_ids: HashSet::new(),
            excluded_song_signatures: HashSet::new(),
            primary_seed_is_derivative: false,
            median_duration_ms: Some(192_000), // ~3m12s session
            last_artist_key: Some(10),
            batch_size: 10,
            now_unix: now,
        };

        let ranked = rank_smart_radio_candidates(&batches, &req);
        let ids: Vec<u64> = ranked.iter().map(|t| t.id).collect();
        assert!(!ids.contains(&504), "queued track must be excluded");
        assert!(!ids.contains(&99), "fast-skipped cooldown track must be excluded");
        assert_eq!(ids[0], 500, "3-seed co-occurring track must rank #1");
        // 3.2-min track 501 must rank ahead of the 90-minute DJ set 502!
        let pos_501 = ids.iter().position(|&id| id == 501).unwrap();
        let pos_502 = ids.iter().position(|&id| id == 502).unwrap();
        assert!(pos_501 < pos_502, "90m DJ set must rank behind session-coherent 3m track");
    }

    #[test]
    fn artist_spacing_eliminates_back_to_back_same_artist_and_honors_80_20_discovery() {
        let now = 1_700_000_000u64;
        let mut taste = TasteProfile::default();

        // Familiar loved artists: 10..18 (play_count > 0, positive affinity)
        for aid in 10..=18u64 {
            let t = mk_track(aid * 100, aid, 190_000, false, "Loved Familiar");
            taste.record_listen(&t, 190.0, true, now - 10_000);
            taste.record_like(Some(&t), aid * 100, true, now - 10_000);
        }

        let s1 = RadioSeed {
            track_id: 1,
            artist_key: Some(10), // Seed #1 is by artist 10!
            weight: 1.0,
            kind: SeedKind::PrimaryAnchor,
            title: "Anchor Song".to_string(),
            artist: "Artist 10".to_string(),
        };
        let s2 = RadioSeed {
            track_id: 2,
            artist_key: Some(11),
            weight: 0.75,
            kind: SeedKind::RecentSession,
            title: "Recent Song".to_string(),
            artist: "Artist 11".to_string(),
        };

        let mut b1 = Vec::new();
        let mut b2 = Vec::new();
        // Add multiple distinct tracks per familiar artist (including artist 10!)
        for aid in 10..=18u64 {
            b1.push(mk_track(
                1000 + aid * 2,
                aid,
                190_000,
                false,
                &format!("Familiar Melody {aid} Alpha"),
            ));
            b1.push(mk_track(
                1001 + aid * 2,
                aid,
                195_000,
                false,
                &format!("Familiar Melody {aid} Beta"),
            ));
        }
        // Add unheard discovery artists 200..=205 (`play_count == 0`) co-occurring in both seeds!
        for did in 200..=205u64 {
            let disc = mk_track(
                5000 + did,
                did,
                192_000,
                false,
                &format!("Fresh Discovery Horizon {did}"),
            );
            b1.push(disc.clone());
            b2.push(disc);
        }

        let req = SmartRadioRequest {
            seeds: vec![s1.clone(), s2.clone()],
            taste: taste.clone(),
            existing_queue_ids: HashSet::new(),
            recent_played_ids: HashSet::new(),
            excluded_song_signatures: HashSet::new(),
            primary_seed_is_derivative: false,
            median_duration_ms: Some(192_000),
            last_artist_key: Some(10),
            batch_size: 18,
            now_unix: now,
        };

        let batch = rank_smart_radio_candidates(&[(s1, b1), (s2, b2)], &req);
        assert_eq!(batch.len(), 18);

        // 1) First track must NOT be by artist 10 (the seed artist that just finished)
        assert_ne!(batch[0].artist_id, Some(10));

        // 2) No two back-to-back tracks share the same artist!
        for pair in batch.windows(2) {
            assert_ne!(
                pair[0].artist_id, pair[1].artist_id,
                "adjacent tracks must never share the same artist"
            );
        }

        // 3) Verify ~80% familiar / ~20% unheard discovery mix (3..=5 discovery tracks out of 18)
        let discovery_cnt = batch
            .iter()
            .filter(|t| taste.artist_play_count_for_track(t) == 0)
            .count();
        assert!(
            (3..=6).contains(&discovery_cnt),
            "expected ~20% discovery artists in 18-track batch, got {discovery_cnt}"
        );
    }

    #[test]
    fn taste_profile_json_roundtrip_enforces_caps_and_40kb_budget() {
        let now = 1_700_000_000u64;
        let mut taste = TasteProfile::default();

        // Insert 420 artists and 680 tracks (above 300 / 500 caps)
        for i in 1..=680u64 {
            let aid = (i % 420) + 1;
            let t = mk_track(
                900_000_000 + i,
                100_000_000 + aid,
                185_000,
                false,
                "Atmospheric Synthwave Night",
            );
            taste.record_listen(&t, 185.0, true, now + i);
        }
        // Star favorite track must survive pruning
        let fav = mk_track(777_777, 888_888, 200_000, false, "All Time Favorite");
        taste.record_like(Some(&fav), 777_777, true, now + 1_000);
        taste.record_listen(&fav, 200.0, true, now + 1_000);

        let dir = std::env::temp_dir().join(format!("motly_taste_{}", std::process::id()));
        let path = dir.join("taste.json");
        taste.save_atomic(&path, now + 1_000).expect("save_atomic");

        let raw = std::fs::read(&path).expect("read taste.json");
        assert!(
            raw.len() < 40 * 1024,
            "taste.json must stay strictly < 40 KB, got {} bytes",
            raw.len()
        );

        let loaded = TasteProfile::load(&path);
        assert!(loaded.artist_len() <= MAX_ARTIST_STATS);
        assert!(loaded.track_len() <= MAX_TRACK_STATS);
        assert!(loaded.artist_affinity(888_888, now + 1_000) > 3.0);
        assert!(loaded.track_score(777_777, now + 1_000) > 3.0);

        // Corrupt JSON gracefully recovers to empty default
        assert_eq!(TasteProfile::from_json_bytes(b"{corrupt").artist_len(), 0);
        assert_eq!(TasteProfile::from_json_bytes(b"{}").track_len(), 0);

        // Background coalesced persistence roundtrips cleanly after flush
        let bg_path = dir.join("taste_bg.json");
        taste.save_background(&bg_path, now + 1_000);
        crate::library::flush_pending_writes();
        let bg_loaded = TasteProfile::load(&bg_path);
        assert!(bg_loaded.artist_affinity(888_888, now + 1_000) > 3.0);
        assert!(bg_loaded.track_score(777_777, now + 1_000) > 3.0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn mk_named_track(
        id: u64,
        artist_id: u64,
        artist_name: &str,
        duration_ms: u64,
        go_plus: bool,
        title: &str,
    ) -> Track {
        let mut t = mk_track(id, artist_id, duration_ms, go_plus, title);
        t.artist = artist_name.to_string();
        t
    }

    #[test]
    fn canonical_song_signature_collapses_covers_karaoke_lofi_mv_and_nfc_variants() {
        let expected = "tình yêu màu nắng";

        let variants = [
            (
                "Đoàn Thúy Trang - Tình Yêu Màu Nắng ft. BigDaddy (Official MV)",
                "Đoàn Thúy Trang",
            ),
            (
                "Đoàn Thuý Trang - Tình Yêu Màu Nắng ft. BigDaddy (Official MV)",
                "VPop Repost Channel",
            ),
            ("Tình yêu màu nắng (Cover by X)", "Singer X"),
            (
                "Tình yêu màu nắng (Acoustic Cover by Hương Ly)",
                "Hương Ly",
            ),
            ("Tình Yêu Màu Nắng [Karaoke Beat]", "Karaoke Việt"),
            ("Tình yêu màu nắng - Lofi Ver", "Chill Lofi"),
            ("TÌNH YÊU MÀU NẮNG | Lofi Ver", "Lofi Station"),
            (
                "Tình Yêu Màu Nắng - Đoàn Thúy Trang x BigDaddy (Official Audio)",
                "Doan Thuy Trang",
            ),
            (
                "Ti\u{0300}nh ye\u{0302}u ma\u{0300}u na\u{0306}\u{0301}ng (Slowed + Reverb) #vpop #chill",
                "Night Vibes",
            ),
            ("MV Tình Yêu Màu Nắng - Nhạc Sống", "Organ Hà Tây"),
        ];

        for (title, artist) in variants {
            assert_eq!(
                canonical_song_signature(title, artist),
                expected,
                "failed to collapse ({title:?}, {artist:?})"
            );
        }

        // Preserve legitimate titles containing words like "Beat" or "Live"
        assert_eq!(
            canonical_song_signature("Michael Jackson - Beat It (Official Video)", "Michael Jackson"),
            "beat it"
        );
        assert_eq!(
            canonical_song_signature("T.I. - Live Your Life ft. Rihanna", "T.I."),
            "live your life"
        );

        // Cover / derivative detector distinguishes official tracks from covers/karaoke/beats/lofi
        assert!(!is_cover_or_derivative(
            "Đoàn Thúy Trang - Tình Yêu Màu Nắng ft. BigDaddy (Official MV)"
        ));
        assert!(!is_cover_or_derivative("Michael Jackson - Beat It"));
        assert!(is_cover_or_derivative("Tình yêu màu nắng (Cover by X)"));
        assert!(is_cover_or_derivative("Tình Yêu Màu Nắng [Karaoke Beat]"));
        assert!(is_cover_or_derivative("Tình yêu màu nắng - Nhạc Sống"));
        assert!(is_cover_or_derivative("Tình yêu màu nắng (Ringtone)"));
        assert!(is_cover_or_derivative("Tình yêu màu nắng (Parody)"));
        assert!(is_cover_or_derivative("Tình yêu màu nắng - Lofi Ver"));
    }

    #[test]
    fn multi_uploader_covers_are_eliminated_and_diverse_official_artists_win() {
        let now = 1_700_000_000u64;
        let taste = TasteProfile::default();

        let anchor = mk_named_track(
            1,
            10,
            "Đoàn Thúy Trang",
            309_000,
            false,
            "Đoàn Thúy Trang - Tình Yêu Màu Nắng ft. BigDaddy (Official MV)",
        );
        let queued_song = mk_named_track(
            2,
            20,
            "Bích Phương",
            223_000,
            false,
            "Bích Phương - Bùa Yêu (Official M/V)",
        );
        let mut history = History::default();
        history.record(
            &mk_named_track(
                3,
                30,
                "Hoàng Thùy Linh",
                210_000,
                false,
                "See Tình - Hoàng Thùy Linh",
            ),
            now - 600,
        );

        let req = SmartRadioRequest::from_app_state(
            Some(&anchor),
            std::slice::from_ref(&queued_song),
            &history,
            &[],
            &[],
            &taste,
            now,
        );

        // 10 covers/remixes/karaoke uploads of "Tình yêu màu nắng" by 10 distinct uploaders & track_ids!
        let cover_titles = [
            "Tình yêu màu nắng (Cover by Singer 1)",
            "Tình Yêu Màu Nắng - Acoustic Cover",
            "Tình yêu màu nắng (VinaHouse Remix)",
            "Tình Yêu Màu Nắng [Karaoke Beat]",
            "Tình yêu màu nắng - Lofi Ver",
            "TÌNH YÊU MÀU NẮNG | Slowed + Reverb",
            "Tình yêu màu nắng (Nhạc Sống Hà Tây)",
            "Tình yêu màu nắng - Sped Up Nightcore",
            "Singer 9 - Tình Yêu Màu Nắng (Live Acoustic)",
            "Tình yêu màu nắng (8D Audio Bootleg)",
        ];
        let mut sc_related = Vec::new();
        for (i, ctitle) in cover_titles.iter().enumerate() {
            let cid = 100 + (i as u64);
            sc_related.push(mk_named_track(
                cid,
                1000 + (i as u64),
                &format!("Cover Uploader {i}"),
                290_000,
                false,
                ctitle,
            ));
        }
        // Cover of a queued song ("Bùa Yêu") and cover of a recent history song ("See Tình") -> must ALSO be blocked!
        sc_related.push(mk_named_track(
            150,
            1500,
            "Another Singer",
            220_000,
            false,
            "Bùa Yêu (Acoustic Cover)",
        ));
        sc_related.push(mk_named_track(
            151,
            1501,
            "DJ TikTok",
            205_000,
            false,
            "See Tình (Speed Up Remix)",
        ));

        // Two uploads of the SAME third song ("Nắng Ấm Xa Dần"): a cover at rank #0 in SC related
        // vs the official Sơn Tùng M-TP song! Official must beat cover (-4.5 penalty), and NEVER admit both!
        sc_related.push(mk_named_track(
            201,
            2001,
            "Random Singer",
            192_000,
            false,
            "Nắng Ấm Xa Dần (Cover by Random)",
        ));
        sc_related.push(mk_named_track(
            202,
            2002,
            "Sơn Tùng M-TP",
            192_000,
            false,
            "Sơn Tùng M-TP - Nắng Ấm Xa Dần",
        ));

        let automix_seed = RadioSeed {
            track_id: anchor.id,
            artist_key: effective_artist_key(&anchor),
            weight: 1.15,
            kind: SeedKind::AutomixCurator,
            title: anchor.title.clone(),
            artist: anchor.artist.clone(),
        };
        let automix_official = vec![
            mk_named_track(301, 3001, "Rhymastic", 240_000, false, "Yêu 5 - Rhymastic"),
            mk_named_track(302, 3002, "MIN", 234_000, false, "MIN - Có Em Chờ (Official MV)"),
            mk_named_track(
                303,
                3003,
                "Phương Ly",
                258_000,
                false,
                "Anh Là Ai - Phương Ly",
            ),
            mk_named_track(
                304,
                3004,
                "JustaTee",
                262_000,
                false,
                "Đã Lỡ Yêu Em Nhiều - JustaTee",
            ),
            mk_named_track(
                305,
                3005,
                "Da LAB",
                283_000,
                false,
                "Gác Lại Âu Lo - Da LAB ft. Miu Lê",
            ),
        ];

        let batches = vec![
            (automix_seed, automix_official),
            (req.seeds[0].clone(), sc_related),
        ];

        let ranked = rank_smart_radio_candidates(&batches, &req);
        let ids: Vec<u64> = ranked.iter().map(|t| t.id).collect();

        // ZERO covers of "Tình yêu màu nắng", "Bùa Yêu" (queued), or "See Tình" (history) admitted!
        for forbidden in (100..=109).chain([150, 151]) {
            assert!(
                !ids.contains(&forbidden),
                "cover/duplicate track {forbidden} must never be admitted: {ids:?}"
            );
        }
        // Official "Nắng Ấm Xa Dần" (202) wins over cover (201), and duplicate cover (201) is blocked!
        assert!(ids.contains(&202), "official song 202 must be admitted");
        assert!(
            !ids.contains(&201),
            "cover 201 of already-selected song 202 must never appear in the same batch"
        );
        // Diverse official V-Pop tracks all present
        for expected_id in [301, 302, 303, 304, 305] {
            assert!(ids.contains(&expected_id), "missing official track {expected_id}");
        }
        assert_eq!(ranked.len(), 6);
    }

    #[test]
    fn innertube_automix_playlist_panel_parser_and_soundcloud_resolver_work() {
        let search_json = serde_json::json!({
            "contents": {
                "tabbedSearchResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [
                                        {
                                            "musicShelfRenderer": {
                                                "contents": [
                                                    {
                                                        "musicResponsiveListItemRenderer": {
                                                            "playlistItemData": { "videoId": "COVER_VID11" },
                                                            "flexColumns": [{
                                                                "musicResponsiveListItemFlexColumnRenderer": {
                                                                    "text": { "runs": [{ "text": "Tình Yêu Màu Nắng (Acoustic Cover)" }] }
                                                                }
                                                            }]
                                                        }
                                                    },
                                                    {
                                                        "musicResponsiveListItemRenderer": {
                                                            "playlistItemData": { "videoId": "0pXU75B6R-g" },
                                                            "flexColumns": [{
                                                                "musicResponsiveListItemFlexColumnRenderer": {
                                                                    "text": { "runs": [{ "text": "Tình Yêu Màu Nắng" }] }
                                                                }
                                                            }]
                                                        }
                                                    }
                                                ]
                                            }
                                        }
                                    ]
                                }
                            }
                        }
                    }]
                }
            }
        });

        let seed_vid = parse_ytm_search_seed_video_id(&search_json, "tình yêu màu nắng", false);
        assert_eq!(seed_vid.as_deref(), Some("0pXU75B6R-g"));

        let next_json = serde_json::json!({
            "contents": {
                "singleColumnMusicWatchNextResultsRenderer": {
                    "tabbedRenderer": {
                        "watchNextTabbedResultsRenderer": {
                            "tabs": [{
                                "tabRenderer": {
                                    "content": {
                                        "musicQueueRenderer": {
                                            "content": {
                                                "playlistPanelRenderer": {
                                                    "contents": [
                                                        {
                                                            "playlistPanelVideoRenderer": {
                                                                "videoId": "0pXU75B6R-g",
                                                                "title": { "runs": [{ "text": "Tình Yêu Màu Nắng" }] },
                                                                "shortBylineText": { "runs": [{ "text": "Đoàn Thuý Trang & BigDaddy" }] },
                                                                "lengthText": { "runs": [{ "text": "5:09" }] }
                                                            }
                                                        },
                                                        {
                                                            "playlistPanelVideoRenderer": {
                                                                "videoId": "COV12345678",
                                                                "title": { "runs": [{ "text": "Nắng Ấm Xa Dần (Cover)" }] },
                                                                "shortBylineText": { "runs": [{ "text": "Cover Channel" }] },
                                                                "lengthText": { "runs": [{ "text": "3:15" }] }
                                                            }
                                                        },
                                                        {
                                                            "playlistPanelVideoRenderer": {
                                                                "videoId": "HrlpCgMgRVo",
                                                                "title": { "runs": [{ "text": "Nắng Ấm Xa Dần" }] },
                                                                "shortBylineText": { "runs": [{ "text": "Sơn Tùng M-TP" }] },
                                                                "lengthText": { "runs": [{ "text": "3:12" }] }
                                                            }
                                                        },
                                                        {
                                                            "playlistPanelVideoWrapperRenderer": {
                                                                "primaryRenderer": {
                                                                    "playlistPanelVideoRenderer": {
                                                                        "videoId": "QFQdIvKSQ2Q",
                                                                        "title": { "runs": [{ "text": "Yêu 5" }] },
                                                                        "shortBylineText": { "runs": [{ "text": "Rhymastic" }] },
                                                                        "lengthText": { "runs": [{ "text": "4:00" }] }
                                                                    }
                                                                }
                                                            }
                                                        },
                                                        {
                                                            "playlistPanelVideoRenderer": {
                                                                "videoId": "9mxTxTRHNMU",
                                                                "title": { "runs": [{ "text": "Da Lo Yeu Em Nhieu" }] },
                                                                "longBylineText": {
                                                                    "runs": [
                                                                        { "text": "JustaTee" },
                                                                        { "text": " • " },
                                                                        { "text": "2017" }
                                                                    ]
                                                                },
                                                                "lengthText": { "runs": [{ "text": "4:22" }] }
                                                            }
                                                        }
                                                    ]
                                                }
                                            }
                                        }
                                    }
                                }
                            }]
                        }
                    }
                }
            }
        });

        let excluded: HashSet<String> = ["tình yêu màu nắng".to_string()].into_iter().collect();
        let recs = parse_ytm_automix_tracks(
            &next_json,
            &excluded,
            "Đoàn Thúy Trang",
            false,
            YTM_AUTOMIX_PARSE_LIMIT,
        );
        assert_eq!(recs.len(), 3);
        assert_eq!(recs[0].video_id, "HrlpCgMgRVo");
        assert_eq!(recs[0].title, "Nắng Ấm Xa Dần");
        assert_eq!(recs[0].artist, "Sơn Tùng M-TP");
        assert_eq!(recs[0].duration_ms, 192_000);
        assert_eq!(recs[1].video_id, "QFQdIvKSQ2Q");
        assert_eq!(recs[1].title, "Yêu 5");
        assert_eq!(recs[2].artist, "JustaTee");
        assert_eq!(recs[2].duration_ms, 262_000);

        // Verify SoundCloud matcher resolves unaccented YTM "Da Lo Yeu Em Nhieu" -> official accented
        // "JustaTee - Đã Lỡ Yêu Em Nhiều" while rejecting Go+ stubs, covers, and 1-hour mixes!
        let sc_candidates = vec![
            mk_named_track(
                901,
                91,
                "JustaTee",
                30_000,
                true,
                "Đã Lỡ Yêu Em Nhiều",
            ),
            mk_named_track(
                902,
                92,
                "Cover Singer",
                260_000,
                false,
                "Đã Lỡ Yêu Em Nhiều (Acoustic Cover)",
            ),
            mk_named_track(
                903,
                93,
                "DJ Nonstop",
                3_600_000,
                false,
                "Đã Lỡ Yêu Em Nhiều",
            ),
            mk_named_track(
                904,
                94,
                "JustaTee Official",
                263_000,
                false,
                "JustaTee - Đã Lỡ Yêu Em Nhiều (Official MV)",
            ),
        ];
        let matched = pick_best_soundcloud_match(&sc_candidates, &recs[2], false)
            .expect("official SoundCloud track must match");
        assert_eq!(matched.id, 904);

        // Verify shared 320-entry unified LruCache roundtrip
        put_cached_automix_item(&recs[2], false, matched.clone());
        assert_eq!(
            get_cached_automix_item(&recs[2], false).map(|t| t.id),
            Some(904)
        );
    }

    #[test]
    fn vietnamese_12_char_accented_token_survives_taste_json_roundtrip_and_caps_panel_at_24() {
        let now = 1_700_500_000u64;
        let vn_token_12 = "đẫmlệướcợđẹp";
        assert_eq!(vn_token_12.chars().count(), 12);
        assert!(
            vn_token_12.len() > 24 && vn_token_12.len() <= 64,
            "12-char accented Vietnamese token must exceed 24 UTF-8 bytes ({} bytes)",
            vn_token_12.len()
        );

        let mut taste = TasteProfile::default();
        let trk = mk_named_track(
            8801,
            88,
            "Nghệ Sĩ Việt",
            210_000,
            false,
            &format!("Bản Tình Ca {vn_token_12}"),
        );
        taste.record_listen(&trk, 210.0, true, now);
        taste.record_like(Some(&trk), 8801, true, now);
        let bonus_before = taste.title_token_bonus(vn_token_12, now);
        assert!(bonus_before > 0.1, "expected positive vibe token weight before save");

        let json_bytes = taste.to_json_bytes(now).expect("serialize taste.json");
        let reloaded = TasteProfile::from_json_bytes(&json_bytes);
        let bonus_after = reloaded.title_token_bonus(vn_token_12, now);
        assert!(
            (bonus_after - bonus_before).abs() < 1e-4,
            "12-char Vietnamese accented token was dropped on taste.json reload: before={bonus_before}, after={bonus_after}"
        );

        // Overlong >16-char tokens are still rejected on reload
        let overlong_json = br#"{"v":1,"tokens":[{"t":"abcdefghijklmno17","w":2.0,"u":1700500000}]}"#;
        let overlong_loaded = TasteProfile::from_json_bytes(overlong_json);
        assert_eq!(overlong_loaded.title_token_bonus("abcdefghijklmno17", now), 0.0);

        // Verify `extract_raw_ytm_panel_items` caps retained items at 24
        let many_entries: Vec<serde_json::Value> = (0..35)
            .map(|i| {
                serde_json::json!({
                    "playlistPanelVideoRenderer": {
                        "videoId": format!("VID_{i:07}"),
                        "title": { "simpleText": format!("Track {i}") },
                        "shortBylineText": { "simpleText": format!("Artist {i}") },
                        "lengthText": { "simpleText": "3:30" }
                    }
                })
            })
            .collect();
        let big_panel = serde_json::json!({
            "playlistPanelRenderer": { "contents": many_entries }
        });
        let raw_panel = extract_raw_ytm_panel_items(&big_panel);
        assert_eq!(raw_panel.len(), 24);
    }
}
