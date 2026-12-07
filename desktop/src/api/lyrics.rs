//! Synced LRC & plain lyrics client for `https://lrclib.net` with SoundCloud title cleanup.
//!
//! SoundCloud uploads frequently include promo tags (`[FREE DL]`, `(Official Audio)`,
//! `(Prod. by ...)`) or embed `"Artist - Title"` inside `track.title` while `track.artist` is a
//! repost channel or label. This module normalizes queries before hitting `/api/get` and
//! `/api/search` with a descriptive `User-Agent`.

use std::sync::OnceLock;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, USER_AGENT};
use reqwest::{Client, StatusCode};
use serde::Deserialize;

pub const LRCLIB_BASE_URL: &str = "https://lrclib.net";
pub const LRCLIB_USER_AGENT: &str = concat!(
    "MotlySCL/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/motly-suana/MotlySCL)"
);

#[derive(Debug, Clone, PartialEq)]
pub struct LyricLine {
    pub time_secs: f64,
    pub text: String,
    /// Enhanced-LRC word/syllable start markers: (Unicode character offset, absolute seconds).
    pub word_timestamps: Vec<(usize, f64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LyricsPayload {
    Synced(Vec<LyricLine>),
    Plain(Vec<String>),
    Instrumental,
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanedTrackQuery {
    pub artist: String,
    pub title: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LrcLibRecord {
    pub track_name: Option<String>,
    pub artist_name: Option<String>,
    pub duration: Option<f64>,
    #[serde(default)]
    pub instrumental: bool,
    pub plain_lyrics: Option<String>,
    pub synced_lyrics: Option<String>,
}

static SHARED_CLIENT: OnceLock<Client> = OnceLock::new();

/// Registers the application's shared `reqwest::Client` so LRCLib requests reuse its
/// `rustls` root store and connection pool instead of allocating a duplicate ~3–4 MB client.
pub fn register_shared_http_client(client: Client) {
    let _ = SHARED_CLIENT.set(client);
}

fn lrclib_http() -> Result<&'static Client, String> {
    if let Some(shared) = SHARED_CLIENT.get() {
        return Ok(shared);
    }
    static FALLBACK_CLIENT: OnceLock<Result<Client, String>> = OnceLock::new();
    FALLBACK_CLIENT
        .get_or_init(|| {
            let mut headers = HeaderMap::new();
            headers.insert(USER_AGENT, HeaderValue::from_static(LRCLIB_USER_AGENT));
            headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
            Client::builder()
                .default_headers(headers)
                .pool_max_idle_per_host(1)
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(10))
                .build()
                .map_err(|e| format!("Failed to build LRCLib HTTP client: {e}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn lrclib_get(http: &Client, url: &str) -> reqwest::RequestBuilder {
    http.get(url)
        .header(USER_AGENT, HeaderValue::from_static(LRCLIB_USER_AGENT))
        .header(ACCEPT, HeaderValue::from_static("application/json"))
        .timeout(Duration::from_secs(10))
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_noise_bracket(inner: &str) -> bool {
    let low = inner.trim().to_lowercase();
    if low.is_empty() {
        return true;
    }
    const NOISE_PREFIXES: &[&str] = &[
        "prod.",
        "prod ",
        "prod by",
        "produced by",
        "feat.",
        "feat ",
        "ft.",
        "ft ",
        "w/",
    ];
    if NOISE_PREFIXES.iter().any(|p| low.starts_with(p)) {
        return true;
    }
    const NOISE_TERMS: &[&str] = &[
        "free dl",
        "free download",
        "out now",
        "premiere",
        "exclusive",
        "official audio",
        "official video",
        "official music video",
        "official lyric",
        "lyric video",
        "lyrics",
        "visualizer",
        "music video",
        "full audio",
        "original mix",
        "extended mix",
        "radio edit",
        "soundcloud",
        "buy link",
        "unreleased",
    ];
    if NOISE_TERMS.iter().any(|t| low.contains(t)) {
        return true;
    }
    matches!(
        low.as_str(),
        "audio" | "video" | "hd" | "hq" | "4k" | "explicit" | "clean" | "remastered"
    )
}

/// Removes SoundCloud bracketed promo/credit clutter while keeping meaningful subtitle tags.
fn strip_bracket_noise(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let open = chars[i];
        let close = match open {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            '【' => Some('】'),
            _ => None,
        };
        if let Some(cl) = close {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == cl) {
                let inner: String = chars[i + 1..i + 1 + rel_end].iter().collect();
                if is_noise_bracket(&inner) {
                    i += rel_end + 2;
                    continue;
                }
            }
        }
        out.push(open);
        i += 1;
    }
    out
}

fn strip_inline_credits_and_tails(raw: &str) -> String {
    let mut s = crate::api::catalog::normalize_nfc(raw);
    if s.get(..11)
        .is_some_and(|p| p.eq_ignore_ascii_case("y2meta.com "))
    {
        s = s[11..].trim_start_matches(['-', ' ']).to_string();
    }
    for ext in [".mp3", ".wav", ".flac", ".m4a", ".ogg"] {
        let start = s.len().saturating_sub(ext.len());
        if s.len() > ext.len()
            && s.get(start..)
                .is_some_and(|p| p.eq_ignore_ascii_case(ext))
        {
            s.truncate(start);
            break;
        }
    }
    // Drop trailing hashtags (#lofi #hiphop ...)
    if let Some(pos) = s.find(" #") {
        s.truncate(pos);
    }
    // Drop pipe-delimited promo suffixes ("Song | FREE DOWNLOAD", "Song | AUDIO")
    if let Some(pos) = s.find(" | ") {
        let tail = s[pos + 3..].to_lowercase();
        if tail.contains("free")
            || tail.contains("download")
            || tail.contains("out now")
            || tail.contains("official")
            || tail.contains("prod")
            || tail.contains("tiktok")
            || tail.trim() == "audio"
            || tail.trim() == "mv"
        {
            s.truncate(pos);
        }
    }
    // Strip unbracketed trailing "prod. ..." / "feat. ..." / SoundCloud upload noise
    // Match at `' '` boundaries in `s` directly so multi-byte UTF-8 case folding never shifts `pos`.
    for marker in [
        " prod. ",
        " prod by ",
        " feat. ",
        " ft. ",
        " sound hot tiktok",
        " hot tiktok",
        " bản chuẩn",
        " ban chuan",
        " full hd",
        " full audio",
    ] {
        let cut_idx = s.match_indices(' ').find_map(|(idx, _)| {
            let matched = if marker.is_ascii() {
                s.get(idx..idx + marker.len())
                    .is_some_and(|sub| sub.eq_ignore_ascii_case(marker))
            } else {
                s[idx..].to_lowercase().starts_with(marker)
            };
            matched.then_some(idx)
        });
        if let Some(pos) = cut_idx {
            s.truncate(pos);
        }
    }
    let trimmed = s
        .trim()
        .trim_matches(|c: char| matches!(c, '-' | '–' | '—' | '|' | '/' | '*' | '"' | '↓'));
    collapse_ws(trimmed)
}

/// Produces up to 2 prioritized `(artist, title)` queries from noisy SoundCloud track metadata.
pub fn clean_soundcloud_metadata(raw_title: &str, uploader: &str) -> Vec<CleanedTrackQuery> {
    let norm_title = crate::api::catalog::normalize_nfc(raw_title);
    let norm_uploader = crate::api::catalog::normalize_nfc(uploader);
    let stripped = strip_inline_credits_and_tails(&strip_bracket_noise(&norm_title));
    let clean_uploader = collapse_ws(
        strip_bracket_noise(&norm_uploader)
            .trim()
            .trim_matches(|c: char| matches!(c, '-' | '|' | '"' | '↓')),
    );

    let mut out = Vec::with_capacity(2);
    for sep in [" - ", " – ", " — ", " | "] {
        if let Some((lhs, rhs)) = stripped.split_once(sep) {
            let artist_part = strip_inline_credits_and_tails(lhs);
            let title_part = strip_inline_credits_and_tails(rhs);
            if !artist_part.is_empty() && !title_part.is_empty() {
                out.push(CleanedTrackQuery {
                    artist: artist_part.clone(),
                    title: title_part.clone(),
                });
                if !clean_uploader.is_empty()
                    && !clean_uploader.eq_ignore_ascii_case(&artist_part)
                    && clean_uploader != "Unknown Artist"
                {
                    out.push(CleanedTrackQuery {
                        artist: clean_uploader,
                        title: title_part,
                    });
                }
                return out;
            }
        }
    }

    let final_title = if stripped.is_empty() {
        collapse_ws(&norm_title)
    } else {
        stripped
    };
    if !final_title.is_empty() {
        out.push(CleanedTrackQuery {
            artist: if clean_uploader == "Unknown Artist" {
                String::new()
            } else {
                clean_uploader
            },
            title: final_title,
        });
    }
    out
}

fn parse_lrc_tag_secs(tag: &str) -> Option<f64> {
    let (mins_str, rest) = tag.trim().split_once(':')?;
    let mins: u64 = mins_str.trim().parse().ok()?;
    let secs: f64 = if let Some((s_part, frac_part)) = rest.split_once('.') {
        let s: u64 = s_part.trim().parse().ok()?;
        let digits = frac_part.trim();
        if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let val: u64 = digits.parse().ok()?;
        let scale = 10f64.powi(digits.len() as i32);
        s as f64 + (val as f64 / scale)
    } else if let Some((s_part, cs_part)) = rest.split_once(':') {
        let s: u64 = s_part.trim().parse().ok()?;
        let cs: u64 = cs_part.trim().parse().ok()?;
        let scale = 10f64.powi(cs_part.trim().len() as i32);
        s as f64 + (cs as f64 / scale)
    } else {
        rest.trim().parse::<f64>().ok()?
    };
    let total = mins as f64 * 60.0 + secs;
    (total.is_finite() && total >= 0.0).then_some(total)
}

/// Parses synced LRC text into sorted [`LyricLine`] entries (supporting multi-timestamp chorus
/// lines and `[offset:+/-ms]` calibration tags).
pub fn parse_lrc(raw: &str) -> Vec<LyricLine> {
    let mut offset_secs = 0.0f64;
    let mut raw_lines: Vec<(f64, String, Vec<(usize, f64)>)> = Vec::new();

    for line in raw.lines() {
        let mut rest = line.trim();
        if rest.is_empty() {
            continue;
        }
        let mut stamps: Vec<f64> = Vec::new();
        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close_idx) = after_open.find(']') else {
                break;
            };
            let inside = &after_open[..close_idx];
            if let Some(off_val) = inside
                .strip_prefix("offset:")
                .or_else(|| inside.strip_prefix("OFFSET:"))
            {
                if let Ok(ms) = off_val.trim().parse::<i64>() {
                    offset_secs = ms as f64 / 1000.0;
                }
                rest = &after_open[close_idx + 1..];
                continue;
            }
            if let Some(t) = parse_lrc_tag_secs(inside) {
                stamps.push(t);
                rest = &after_open[close_idx + 1..];
            } else {
                // Non-timestamp metadata tag like [ar:...], [ti:...], [by:...]
                rest = &after_open[close_idx + 1..];
                break;
            }
        }
        if stamps.is_empty() {
            continue;
        }
        let (text, word_timestamps) = parse_enhanced_lyric_text(rest, offset_secs);
        if text.is_empty() {
            continue;
        }
        for t in stamps {
            raw_lines.push(((t + offset_secs).max(0.0), text.clone(), word_timestamps.clone()));
        }
    }

    raw_lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    raw_lines
        .into_iter()
        .map(|(time_secs, text, word_timestamps)| LyricLine { time_secs, text, word_timestamps })
        .collect()
}


/// Removes Enhanced-LRC inline timestamps while preserving Unicode character offsets.
fn parse_enhanced_lyric_text(raw: &str, offset_secs: f64) -> (String, Vec<(usize, f64)>) {
    let raw = raw.trim_start();
    let mut text = String::with_capacity(raw.len());
    let mut markers = Vec::new();
    let mut byte_index = 0usize;
    while byte_index < raw.len() {
        if raw.as_bytes()[byte_index] == b'<' {
            if let Some(relative_end) = raw[byte_index + 1..].find('>') {
                let end = byte_index + 1 + relative_end;
                let tag = &raw[byte_index + 1..end];
                let timestamp = parse_lrc_tag_secs(tag).or_else(|| {
                    let mut parts = tag.split(':');
                    let hours = parts.next()?.parse::<u64>().ok()?;
                    let minutes = parts.next()?.parse::<u64>().ok()?;
                    let seconds = parts.next()?.parse::<f64>().ok()?;
                    if parts.next().is_some() || minutes >= 60 || seconds >= 60.0 { return None; }
                    Some(hours as f64 * 3600.0 + minutes as f64 * 60.0 + seconds)
                });
                if let Some(timestamp) = timestamp {
                    markers.push((text.chars().count(), (timestamp + offset_secs).max(0.0)));
                    byte_index = end + 1;
                    continue;
                }
            }
        }
        let ch = raw[byte_index..].chars().next().expect("valid UTF-8 boundary");
        text.push(ch);
        byte_index += ch.len_utf8();
    }
    let text = text.trim_end().to_string();
    markers.retain(|(offset, _)| *offset <= text.chars().count());
    (text, markers)
}

/// Splits plain unsynced lyrics into clean display lines while preserving stanza breaks.
pub fn parse_plain_lyrics(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut prev_blank = true;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !prev_blank {
                out.push(String::new());
                prev_blank = true;
            }
        } else {
            out.push(trimmed.to_string());
            prev_blank = false;
        }
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out
}

/// Binary-searches the active synced lyric line at `pos_secs` (with a 60 ms visual lead).
pub fn active_lyric_index(lines: &[LyricLine], pos_secs: f64) -> Option<usize> {
    if lines.is_empty() || !pos_secs.is_finite() {
        return None;
    }
    let idx = lines.partition_point(|l| l.time_secs <= pos_secs + 0.06);
    idx.checked_sub(1)
}

pub fn record_to_payload(rec: LrcLibRecord) -> Option<LyricsPayload> {
    if let Some(ref lrc) = rec.synced_lyrics {
        let parsed = parse_lrc(lrc);
        if !parsed.is_empty() {
            return Some(LyricsPayload::Synced(parsed));
        }
    }
    if let Some(ref plain) = rec.plain_lyrics {
        let lines = parse_plain_lyrics(plain);
        if !lines.is_empty() {
            return Some(LyricsPayload::Plain(lines));
        }
    }
    if rec.instrumental {
        return Some(LyricsPayload::Instrumental);
    }
    None
}

fn norm_cmp(s: &str) -> String {
    crate::api::catalog::normalize_nfc(s)
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Scores `/api/search` candidates, preferring synced lyrics + close title/artist/duration match.
pub fn pick_best_record(
    records: Vec<LrcLibRecord>,
    query: &CleanedTrackQuery,
    target_duration_secs: Option<f64>,
) -> Option<LyricsPayload> {
    let want_title = norm_cmp(&query.title);
    let want_artist = norm_cmp(&query.artist);
    let want_title_words: Vec<&str> = want_title.split_whitespace().collect();
    let want_artist_words: Vec<&str> = want_artist.split_whitespace().collect();

    let mut best: Option<(i32, LrcLibRecord)> = None;
    for rec in records {
        let has_synced = rec
            .synced_lyrics
            .as_deref()
            .is_some_and(|s| !parse_lrc(s).is_empty());
        let has_plain = rec
            .plain_lyrics
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        if !has_synced && !has_plain && !rec.instrumental {
            continue;
        }

        let got_title = rec.track_name.as_deref().map(norm_cmp).unwrap_or_default();
        let mut title_matched = want_title.is_empty();
        let mut score = 0i32;
        if !want_title.is_empty() {
            if got_title == want_title {
                score += 60;
                title_matched = true;
            } else if !got_title.is_empty()
                && (got_title.contains(&want_title) || want_title.contains(&got_title))
            {
                score += 35;
                title_matched = true;
            } else if !want_title_words.is_empty() {
                let hits = want_title_words
                    .iter()
                    .filter(|w| got_title.split_whitespace().any(|gw| gw == **w))
                    .count();
                if hits * 2 >= want_title_words.len() && hits > 0 {
                    score += 20;
                    title_matched = true;
                }
            }
        }
        if !title_matched {
            continue;
        }

        if has_synced {
            score += 100;
        } else if has_plain {
            score += 40;
        } else if rec.instrumental {
            score += 10;
        }

        let got_artist = rec.artist_name.as_deref().map(norm_cmp).unwrap_or_default();
        if !want_artist.is_empty() {
            if got_artist == want_artist {
                score += 45;
            } else if !got_artist.is_empty()
                && (got_artist.contains(&want_artist) || want_artist.contains(&got_artist))
            {
                score += 25;
            } else if !want_artist_words.is_empty() {
                let hits = want_artist_words
                    .iter()
                    .filter(|w| got_artist.split_whitespace().any(|gw| gw == **w))
                    .count();
                if hits > 0 {
                    score += 18;
                } else {
                    score -= 20;
                }
            }
        }

        if let (Some(want_d), Some(got_d)) = (target_duration_secs, rec.duration) {
            let diff = (want_d - got_d).abs();
            if diff <= 3.0 {
                score += 35;
            } else if diff <= 10.0 {
                score += 18;
            } else if diff > 45.0 {
                score -= 25;
            }
        }

        if best.as_ref().is_none_or(|(b, _)| score > *b) {
            best = Some((score, rec));
        }
    }

    best.and_then(|(_, rec)| record_to_payload(rec))
}

/// Fetches synced LRC (or plain fallback) from `https://lrclib.net/api/get` with `/api/search`
/// fallback for the active track.
pub async fn fetch_lyrics_for_track(
    raw_title: &str,
    uploader: &str,
    duration_ms: u64,
) -> Result<LyricsPayload, String> {
    let candidates = clean_soundcloud_metadata(raw_title, uploader);
    if candidates.is_empty() {
        return Ok(LyricsPayload::NotFound);
    }
    let http = lrclib_http()?;
    // Omit duration on <=35s tracks so 30s SoundCloud previews still match full-song lyrics.
    let full_dur_secs = (duration_ms > 35_000).then_some(duration_ms as f64 / 1000.0);
    let mut last_net_err: Option<String> = None;
    let mut any_http_ok = false;

    // 1. Exact lookup on primary candidate via `/api/get`
    let primary = &candidates[0];
    if !primary.artist.is_empty() && !primary.title.is_empty() {
        let mut get_url = format!(
            "{LRCLIB_BASE_URL}/api/get?artist_name={}&track_name={}",
            urlencoding::encode(&primary.artist),
            urlencoding::encode(&primary.title),
        );
        if let Some(d) = full_dur_secs {
            get_url.push_str(&format!("&duration={}", d.round() as u64));
        }
        match lrclib_get(http, &get_url).send().await {
            Ok(resp) if resp.status().is_success() => {
                any_http_ok = true;
                if let Ok(rec) = resp.json::<LrcLibRecord>().await {
                    if let Some(payload) = record_to_payload(rec) {
                        return Ok(payload);
                    }
                }
            }
            Ok(resp) if resp.status() == StatusCode::NOT_FOUND => {
                any_http_ok = true;
            }
            Ok(resp) => {
                last_net_err = Some(format!("LRCLib HTTP {}", resp.status()));
            }
            Err(e) => {
                last_net_err = Some(format!("LRCLib network error: {e}"));
            }
        }
    }

    // 2. Fuzzy `/api/search` fallback across cleaned candidates + Vietnamese `Title - Artist` swap
    let mut search_candidates: Vec<CleanedTrackQuery> = candidates.iter().take(2).cloned().collect();
    if !primary.artist.is_empty() && !primary.title.is_empty() {
        let swapped = CleanedTrackQuery {
            artist: primary.title.clone(),
            title: primary.artist.clone(),
        };
        if !search_candidates.contains(&swapped) {
            search_candidates.insert(1, swapped);
        }
    }

    for cand in &search_candidates {
        let search_url = if !cand.artist.is_empty() {
            format!(
                "{LRCLIB_BASE_URL}/api/search?artist_name={}&track_name={}",
                urlencoding::encode(&cand.artist),
                urlencoding::encode(&cand.title),
            )
        } else {
            format!(
                "{LRCLIB_BASE_URL}/api/search?q={}",
                urlencoding::encode(&cand.title),
            )
        };
        match lrclib_get(http, &search_url).send().await {
            Ok(resp) if resp.status().is_success() => {
                any_http_ok = true;
                if let Ok(list) = resp.json::<Vec<LrcLibRecord>>().await {
                    if let Some(payload) = pick_best_record(list, cand, full_dur_secs) {
                        return Ok(payload);
                    }
                }
            }
            Ok(resp) => {
                last_net_err = Some(format!("LRCLib search HTTP {}", resp.status()));
            }
            Err(e) => {
                last_net_err = Some(format!("LRCLib search error: {e}"));
            }
        }
    }

    // 3. Broad `q=` query + title-only fallback (handles `MTP` vs `M-TP` hyphen/spelling differences)
    let mut broad_queries: Vec<(String, &CleanedTrackQuery)> = Vec::with_capacity(3);
    if !primary.artist.is_empty() {
        broad_queries.push((format!("{} {}", primary.artist, primary.title), primary));
        broad_queries.push((primary.title.clone(), primary));
        if search_candidates.len() > 1 && search_candidates[1].title == primary.artist {
            broad_queries.push((search_candidates[1].title.clone(), &search_candidates[1]));
        }
    }
    for (broad_q, ref_cand) in broad_queries {
        let broad_url = format!(
            "{LRCLIB_BASE_URL}/api/search?q={}",
            urlencoding::encode(&broad_q),
        );
        match lrclib_get(http, &broad_url).send().await {
            Ok(resp) if resp.status().is_success() => {
                any_http_ok = true;
                if let Ok(list) = resp.json::<Vec<LrcLibRecord>>().await {
                    if let Some(payload) = pick_best_record(list, ref_cand, full_dur_secs) {
                        return Ok(payload);
                    }
                }
            }
            Ok(resp) => {
                last_net_err = Some(format!("LRCLib search HTTP {}", resp.status()));
            }
            Err(e) => {
                last_net_err = Some(format!("LRCLib search error: {e}"));
            }
        }
    }

    if any_http_ok {
        Ok(LyricsPayload::NotFound)
    } else {
        Err(last_net_err.unwrap_or_else(|| "LRCLib unreachable".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_soundcloud_titles_and_splits_artist_dash_title() {
        let cands = clean_soundcloud_metadata(
            "Juice WRLD - Lucid Dreams (Official Audio) [FREE DL] (Prod. Nick Mira) #emo",
            "RepostChannel",
        );
        assert_eq!(cands.len(), 2);
        assert_eq!(
            cands[0],
            CleanedTrackQuery {
                artist: "Juice WRLD".to_string(),
                title: "Lucid Dreams".to_string(),
            }
        );
        assert_eq!(cands[1].artist, "RepostChannel");
        assert_eq!(cands[1].title, "Lucid Dreams");

        let vn = clean_soundcloud_metadata(
            "Sơn Tùng M-TP — Chúng Ta Của Hiện Tại (Official Music Video) [HQ]",
            "Sơn Tùng M-TP",
        );
        assert_eq!(vn.len(), 1);
        assert_eq!(vn[0].artist, "Sơn Tùng M-TP");
        assert_eq!(vn[0].title, "Chúng Ta Của Hiện Tại");
    }

    #[test]
    fn parses_synced_lrc_multi_stamps_fractions_and_offset() {
        let lrc = "\
[ar:Daft Punk]
[ti:Harder Better]
[offset:500]
[00:10.00]Work it
[00:12.250][00:24.50]Make it better
[00:15]Do it faster
[00:18.00]   
";
        let lines = parse_lrc(lrc);
        assert_eq!(lines.len(), 4);
        assert!((lines[0].time_secs - 10.5).abs() < 1e-6);
        assert_eq!(lines[0].text, "Work it");
        assert!((lines[1].time_secs - 12.75).abs() < 1e-6);
        assert_eq!(lines[1].text, "Make it better");
        assert!((lines[2].time_secs - 15.5).abs() < 1e-6);
        assert_eq!(lines[2].text, "Do it faster");
        assert!((lines[3].time_secs - 25.0).abs() < 1e-6);
        assert_eq!(lines[3].text, "Make it better");
    }


    #[test]
    fn parses_enhanced_lrc_word_timestamps_and_strips_inline_tags() {
        let lines = parse_lrc("[00:10.00]<00:10.00>你好，<00:10.50>世界！");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "你好，世界！");
        assert_eq!(lines[0].word_timestamps.len(), 2);
        assert_eq!(lines[0].word_timestamps[0], (0, 10.0));
        assert_eq!(lines[0].word_timestamps[1], (3, 10.5));
    }

    #[test]
    fn parses_enhanced_lrc_hour_minute_second_timestamp() {
        let lines = parse_lrc("[00:10.00]<00:00:10.250>one <00:00:10.750>two");
        assert_eq!(lines[0].word_timestamps[0], (0, 10.25));
        assert_eq!(lines[0].word_timestamps[1], (4, 10.75));
    }

    #[test]
    fn active_lyric_index_tracks_playback_position_accurately() {
        let lines = vec![
            LyricLine {
                time_secs: 4.0,
                text: "First".into(),
                word_timestamps: Vec::new(),
            },
            LyricLine {
                time_secs: 9.5,
                text: "Second".into(),
                word_timestamps: Vec::new(),
            },
            LyricLine {
                time_secs: 15.0,
                text: "Third".into(),
                word_timestamps: Vec::new(),
            },
        ];
        assert_eq!(active_lyric_index(&lines, 0.0), None);
        assert_eq!(active_lyric_index(&lines, 4.0), Some(0));
        assert_eq!(active_lyric_index(&lines, 9.40), Some(0));
        assert_eq!(active_lyric_index(&lines, 9.50), Some(1));
        assert_eq!(active_lyric_index(&lines, 99.0), Some(2));
        assert_eq!(active_lyric_index(&lines, f64::NAN), None);
    }

    #[test]
    fn pick_best_record_prefers_synced_and_matching_duration() {
        let q = CleanedTrackQuery {
            artist: "Porter Robinson".into(),
            title: "Shelter".into(),
        };
        let recs = vec![
            LrcLibRecord {
                track_name: Some("Shelter".into()),
                artist_name: Some("Porter Robinson".into()),
                duration: Some(219.0),
                instrumental: false,
                plain_lyrics: Some("Plain only".into()),
                synced_lyrics: None,
            },
            LrcLibRecord {
                track_name: Some("Shelter".into()),
                artist_name: Some("Porter Robinson & Madeon".into()),
                duration: Some(219.0),
                instrumental: false,
                plain_lyrics: Some("Plain".into()),
                synced_lyrics: Some("[00:12.00]I could never find the right way".into()),
            },
        ];
        let picked = pick_best_record(recs, &q, Some(220.0)).expect("must pick a record");
        assert!(matches!(picked, LyricsPayload::Synced(_)));
    }

    #[test]
    fn shared_http_client_preserves_lrclib_user_agent_header() {
        let sc = crate::api::SoundCloudClient::new(None, None).expect("SoundCloudClient");
        let http = lrclib_http().expect("shared client");
        let req = lrclib_get(http, &format!("{LRCLIB_BASE_URL}/api/get?track_name=Test"))
            .build()
            .expect("build request");
        assert_eq!(
            req.headers().get(USER_AGENT).and_then(|v| v.to_str().ok()),
            Some(LRCLIB_USER_AGENT)
        );
        assert_eq!(
            req.headers().get(ACCEPT).and_then(|v| v.to_str().ok()),
            Some("application/json")
        );
        // Second SoundCloudClient::new is idempotent on OnceLock.
        register_shared_http_client(sc.http_client());
    }

    #[test]
    fn cleans_vietnamese_nfd_pipe_and_banchuan_titles_and_matches_mtp_hyphen_variant() {
        let nfd_cands = clean_soundcloud_metadata(
            "Chu\u{0301}ng ta cu\u{0309}a hie\u{0323}\u{0302}n ta\u{0323}i - Sơn Tùng MTP bản chuẩn.mp3",
            "Nhạc Trẻ Hot",
        );
        assert!(!nfd_cands.is_empty());
        assert_eq!(nfd_cands[0].artist, "Chúng ta của hiện tại");
        assert_eq!(nfd_cands[0].title, "Sơn Tùng MTP");

        let pipe_cands = clean_soundcloud_metadata("THIÊN LÝ ƠI | JACK  J97", "J97");
        assert!(!pipe_cands.is_empty());
        assert_eq!(pipe_cands[0].artist, "THIÊN LÝ ƠI");
        assert_eq!(pipe_cands[0].title, "JACK J97");

        // Multi-byte UTF-8 boundary regression (`'à'` spans bytes 10..12)
        let mb_cands = clean_soundcloud_metadata(
            "Đừng Làm Trái Tim Anh Đau - Sơn Tùng M-TP sound hot tiktok",
            "Sơn Tùng",
        );
        assert_eq!(mb_cands[0].artist, "Đừng Làm Trái Tim Anh Đau");
        assert_eq!(mb_cands[0].title, "Sơn Tùng M-TP");

        let swapped = CleanedTrackQuery {
            artist: nfd_cands[0].title.clone(),
            title: nfd_cands[0].artist.clone(),
        };
        let recs = vec![
            LrcLibRecord {
                track_name: Some("Cơn Mưa Ngang Qua".into()),
                artist_name: Some("Sơn Tùng M-TP".into()),
                duration: Some(235.0),
                instrumental: false,
                plain_lyrics: Some("Wrong song".into()),
                synced_lyrics: Some("[00:10.00]Wrong song".into()),
            },
            LrcLibRecord {
                track_name: Some("Chúng Ta Của Hiện Tại".into()),
                artist_name: Some("Sơn Tùng M-TP".into()),
                duration: Some(301.0),
                instrumental: false,
                plain_lyrics: Some("Mùa thu mang giấc mơ quay về".into()),
                synced_lyrics: Some("[00:28.10]Mùa thu mang giấc mơ quay về".into()),
            },
        ];
        let picked = pick_best_record(recs, &swapped, Some(301.0))
            .expect("must match MTP vs M-TP synced lyrics");
        match picked {
            LyricsPayload::Synced(lines) => {
                assert_eq!(lines.len(), 1);
                assert_eq!(lines[0].text, "Mùa thu mang giấc mơ quay về");
            }
            other => panic!("expected Synced lyrics, got {other:?}"),
        }
    }
}
