//! [spotify-yt-import] Pure-Rust keyless Spotify, YouTube & YouTube Music link importer:
//! - Universal parser (`parse_external_music_url`, `is_external_music_url`) for all Spotify web/embed/intl
//!   URLs, `spotify:` URIs, YouTube & YouTube Music `playlist?list=`, `watch?v=`, `youtu.be/`, and `browse/` links.
//! - Keyless metadata extractors reusing `SoundCloudClient`'s HTTP pool:
//!   - Spotify Embed `__NEXT_DATA__` slice parser + `oembed` / HTML `<meta>` single-track fallback.
//!   - YouTube Music InnerTube `WEB_REMIX` `browse` / `next` + YouTube `WEB` `browse` (`playlistVideoRenderer`
//!     and `lockupViewModel`) + `oembed` fallback.
//! - Bounded 4-concurrent anti-cover SoundCloud stream matcher with a 256-entry `LruCache<String, Track>`,
//!   penalizing covers/karaoke/nhạc sống/beats/30s previews, matching duration (`±5s`) and artist tokens,
//!   while preserving clean official Spotify/YouTube titles, artists, and cover artwork.
//! - Off-thread atomic `imported_playlists.json` persistence so imported playlists stay accessible anytime
//!   even without a SoundCloud account.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use futures_util::future::join_all;
use reqwest::header::{ACCEPT, REFERER};
use serde::{Deserialize, Serialize};
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

use crate::api::discover::Resolved;
use crate::api::ytmusic::{
    contains_whole_phrase, global_resolve_semaphore, requested_derivative_mask,
    unified_track_cache_get, unified_track_cache_put, upgrade_ytm_thumbnail_url,
    CANONICAL_CACHE_CAPACITY, YTM_ORIGIN,
};
use crate::api::{
    read_html_head_bounded, read_response_bytes_capped, SoundCloudClient,
    MAX_SPOTIFY_EMBED_HTML_BYTES, MAX_SPOTIFY_HEAD_HTML_BYTES,
};
use crate::i18n::Language;
use crate::models::{Playlist, Track};

/// Maximum tracks matched during initial playlist/album import so weak PCs stay snappy.
pub const MAX_IMPORT_PLAYLIST_TRACKS: usize = 60;
/// Maximum concurrent SoundCloud search requests during playlist import.
#[allow(dead_code)]
pub const MAX_IMPORT_CONCURRENCY: usize = 4;
/// Bounded LRU cache capacity shared via `ytmusic::CANONICAL_CACHE_CAPACITY` (`320`).
#[allow(dead_code)]
pub const IMPORT_MATCH_CACHE_CAP: usize = CANONICAL_CACHE_CAPACITY;
/// Maximum saved imported playlists persisted locally in `imported_playlists.json`.
pub const MAX_SAVED_IMPORTED_PLAYLISTS: usize = 32;

const IMPORTED_TAG_MASK: u64 = 0xFF00_0000_0000_0000;
const IMPORTED_TAG_SPOTIFY: u64 = 0x5100_0000_0000_0000;
const IMPORTED_TAG_YTM: u64 = 0x5200_0000_0000_0000;
const IMPORTED_TAG_YOUTUBE: u64 = 0x5300_0000_0000_0000;
const IMPORTED_HASH_MASK: u64 = 0x00FF_FFFF_FFFF_FFFF;

/// External music service platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalPlatform {
    Spotify,
    YouTubeMusic,
    YouTube,
}

impl ExternalPlatform {
    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::Spotify => "SPOTIFY",
            Self::YouTubeMusic => "YOUTUBE MUSIC",
            Self::YouTube => "YOUTUBE",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Spotify => "Spotify",
            Self::YouTubeMusic => "YouTube Music",
            Self::YouTube => "YouTube",
        }
    }

    pub const fn badge_rgb(self) -> [u8; 3] {
        match self {
            Self::Spotify => [29, 185, 84],
            Self::YouTubeMusic | Self::YouTube => [255, 78, 69],
        }
    }

    const fn id_tag(self) -> u64 {
        match self {
            Self::Spotify => IMPORTED_TAG_SPOTIFY,
            Self::YouTubeMusic => IMPORTED_TAG_YTM,
            Self::YouTube => IMPORTED_TAG_YOUTUBE,
        }
    }
}

/// Resource kind for Spotify links and URIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpotifyKind {
    Track,
    Album,
    Playlist,
}

impl SpotifyKind {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Album => "album",
            Self::Playlist => "playlist",
        }
    }

    fn from_segment(seg: &str) -> Option<Self> {
        match seg.to_ascii_lowercase().as_str() {
            "track" | "tracks" => Some(Self::Track),
            "album" | "albums" => Some(Self::Album),
            "playlist" | "playlists" => Some(Self::Playlist),
            _ => None,
        }
    }
}

/// Parsed external Spotify, YouTube, or YouTube Music URL / URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalMusicLink {
    Spotify {
        kind: SpotifyKind,
        id: String,
    },
    YouTubePlaylist {
        platform: ExternalPlatform,
        list_id: String,
        fallback_video_id: Option<String>,
    },
    YouTubeAlbum {
        browse_id: String,
    },
    YouTubeTrack {
        platform: ExternalPlatform,
        video_id: String,
    },
}

impl ExternalMusicLink {
    pub const fn platform(&self) -> ExternalPlatform {
        match self {
            Self::Spotify { .. } => ExternalPlatform::Spotify,
            Self::YouTubeAlbum { .. } => ExternalPlatform::YouTubeMusic,
            Self::YouTubePlaylist { platform, .. } | Self::YouTubeTrack { platform, .. } => {
                *platform
            }
        }
    }

    pub const fn is_collection(&self) -> bool {
        matches!(
            self,
            Self::Spotify {
                kind: SpotifyKind::Playlist | SpotifyKind::Album,
                ..
            } | Self::YouTubePlaylist { .. }
                | Self::YouTubeAlbum { .. }
        )
    }
}

/// Clean track metadata extracted from Spotify or YouTube before SoundCloud stream matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalTrackMeta {
    pub title: String,
    pub artist: String,
    pub duration_ms: Option<u64>,
    pub artwork_url: Option<String>,
    pub source_id: Option<String>,
}

/// Extracted single track or playlist/album tracklist from an external platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalEntity {
    Track {
        platform: ExternalPlatform,
        track: ExternalTrackMeta,
    },
    Collection {
        platform: ExternalPlatform,
        source_key: String,
        title: String,
        creator: String,
        is_album: bool,
        artwork_url: Option<String>,
        tracks: Vec<ExternalTrackMeta>,
    },
}

// ── Synthetic Imported Playlist IDs ──────────────────────────────────────────

/// Encodes a deterministic `u64` playlist ID carrying the `ExternalPlatform` tag in its top byte
/// (`0x51..=0x53`), never colliding with SoundCloud numeric IDs or synthetic artist hashes.
pub fn synthetic_imported_playlist_id(platform: ExternalPlatform, source_key: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in source_key.trim().as_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let body = (hash & IMPORTED_HASH_MASK).max(1);
    platform.id_tag() | body
}

/// Returns the originating `ExternalPlatform` if `playlist_id` is an imported external playlist.
pub const fn imported_playlist_platform(playlist_id: u64) -> Option<ExternalPlatform> {
    match playlist_id & IMPORTED_TAG_MASK {
        IMPORTED_TAG_SPOTIFY => Some(ExternalPlatform::Spotify),
        IMPORTED_TAG_YTM => Some(ExternalPlatform::YouTubeMusic),
        IMPORTED_TAG_YOUTUBE => Some(ExternalPlatform::YouTube),
        _ => None,
    }
}

/// True when `playlist_id` belongs to an imported Spotify/YouTube playlist or album.
pub const fn is_imported_playlist_id(playlist_id: u64) -> bool {
    imported_playlist_platform(playlist_id).is_some()
}

// ── Text Cleaning & Unicode Helpers ──────────────────────────────────────────

fn clean_display_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.nfc() {
        if matches!(
            ch,
            '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{200e}' | '\u{200f}' | '\u{2068}' | '\u{2069}' | '\u{feff}'
        ) {
            continue;
        }
        if ch == '\u{00a0}' || ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

fn unescape_basic_html(raw: &str) -> String {
    if !raw.contains('&') {
        return clean_display_text(raw);
    }
    let replaced = raw
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&#X27;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ");
    clean_display_text(&replaced)
}

/// Folds Vietnamese & Latin diacritics (`đ -> d`, NFD strip combining marks) and lowercases
/// into space-separated alphanumeric tokens for resilient matching.
fn fold_search_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.nfd() {
        if is_combining_mark(ch) {
            continue;
        }
        let mapped = match ch {
            'đ' | 'Đ' => 'd',
            c => c,
        };
        if mapped.is_alphanumeric() {
            for lc in mapped.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

// ── 1. Universal Music Link Parser ───────────────────────────────────────────

fn is_valid_id_token(s: &str, min_len: usize, max_len: usize) -> bool {
    let len = s.len();
    len >= min_len
        && len <= max_len
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Returns `true` when a YouTube `list=` parameter represents an importable playlist/album
/// rather than an ephemeral personal mix (`RDAMVM...`, `RDMM`, `WL`, `LL`, `LM`).
fn is_importable_yt_list_id(list_id: &str) -> bool {
    let clean = list_id
        .strip_prefix("VL")
        .or_else(|| list_id.strip_prefix("vl"))
        .unwrap_or(list_id);
    if !is_valid_id_token(clean, 4, 128) {
        return false;
    }
    let upper = clean.to_ascii_uppercase();
    if matches!(upper.as_str(), "WL" | "LL" | "LM") {
        return false;
    }
    if upper.starts_with("RD") && !upper.starts_with("RDCLAK5UY_") {
        return false;
    }
    true
}

fn clean_yt_list_id(raw: &str) -> String {
    raw.strip_prefix("VL")
        .unwrap_or(raw)
        .trim()
        .to_string()
}

/// Parses any supported Spotify, YouTube, or YouTube Music link or URI.
pub fn parse_external_music_url(input: &str) -> Option<ExternalMusicLink> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return None;
    }

    let lower = trimmed.to_ascii_lowercase();

    // 1. Native `spotify:` URIs (`spotify:playlist:{id}`, `spotify:user:{u}:playlist:{id}`, etc.)
    if lower.starts_with("spotify:") {
        let parts: Vec<&str> = trimmed.split(':').filter(|s| !s.is_empty()).collect();
        return match parts.as_slice() {
            [_, kind_raw, id] => {
                let kind = SpotifyKind::from_segment(kind_raw)?;
                is_valid_id_token(id, 4, 64).then(|| ExternalMusicLink::Spotify {
                    kind,
                    id: (*id).to_string(),
                })
            }
            [_, user_lit, _user, kind_raw, id] if user_lit.eq_ignore_ascii_case("user") => {
                let kind = SpotifyKind::from_segment(kind_raw)?;
                is_valid_id_token(id, 4, 64).then(|| ExternalMusicLink::Spotify {
                    kind,
                    id: (*id).to_string(),
                })
            }
            _ => None,
        };
    }

    // 2. HTTP(S) or bare host URLs
    let with_scheme = if lower.starts_with("https://") || lower.starts_with("http://") {
        trimmed.to_string()
    } else if [
        "open.spotify.com/",
        "play.spotify.com/",
        "music.youtube.com/",
        "www.youtube.com/",
        "youtube.com/",
        "m.youtube.com/",
        "youtu.be/",
        "www.youtu.be/",
    ]
    .iter()
    .any(|p| lower.starts_with(p))
    {
        format!("https://{trimmed}")
    } else {
        return None;
    };

    let parsed = url::Url::parse(&with_scheme).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let segments: Vec<&str> = parsed
        .path_segments()
        .map(|it| it.filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();

    match host.as_str() {
        "open.spotify.com" | "play.spotify.com" => {
            // Strip optional `/intl-xx`, `/embed`, `/embed-legacy`, `/user/<name>` prefixes
            let mut idx = 0;
            while idx < segments.len() {
                let seg_low = segments[idx].to_ascii_lowercase();
                if seg_low.starts_with("intl-")
                    || seg_low == "embed"
                    || seg_low == "embed-legacy"
                {
                    idx += 1;
                } else if seg_low == "user" && idx + 2 < segments.len() {
                    idx += 2;
                } else {
                    break;
                }
            }
            let kind = SpotifyKind::from_segment(segments.get(idx)?)?;
            let id = *segments.get(idx + 1)?;
            is_valid_id_token(id, 4, 64).then(|| ExternalMusicLink::Spotify {
                kind,
                id: id.to_string(),
            })
        }
        "youtu.be" | "www.youtu.be" => {
            let vid = *segments.first()?;
            if !is_valid_id_token(vid, 6, 32) {
                return None;
            }
            let list_param = parsed
                .query_pairs()
                .find(|(k, _)| k == "list")
                .map(|(_, v)| v.into_owned());
            if let Some(list_raw) = list_param.filter(|l| is_importable_yt_list_id(l)) {
                return Some(ExternalMusicLink::YouTubePlaylist {
                    platform: ExternalPlatform::YouTube,
                    list_id: clean_yt_list_id(&list_raw),
                    fallback_video_id: Some(vid.to_string()),
                });
            }
            Some(ExternalMusicLink::YouTubeTrack {
                platform: ExternalPlatform::YouTube,
                video_id: vid.to_string(),
            })
        }
        "music.youtube.com" | "youtube.com" | "www.youtube.com" | "m.youtube.com" => {
            let platform = if host == "music.youtube.com" {
                ExternalPlatform::YouTubeMusic
            } else {
                ExternalPlatform::YouTube
            };
            let first = segments.first().map(|s| s.to_ascii_lowercase());
            let mut vid_param: Option<String> = None;
            let mut list_param: Option<String> = None;
            for (k, v) in parsed.query_pairs() {
                if k == "v" && vid_param.is_none() && !v.trim().is_empty() {
                    vid_param = Some(v.trim().to_string());
                } else if k == "list" && list_param.is_none() && !v.trim().is_empty() {
                    list_param = Some(v.trim().to_string());
                }
            }

            match first.as_deref() {
                Some("playlist") => {
                    let list_raw = list_param?;
                    if !is_valid_id_token(list_raw.strip_prefix("VL").unwrap_or(&list_raw), 4, 128)
                    {
                        return None;
                    }
                    Some(ExternalMusicLink::YouTubePlaylist {
                        platform,
                        list_id: clean_yt_list_id(&list_raw),
                        fallback_video_id: vid_param.filter(|v| is_valid_id_token(v, 6, 32)),
                    })
                }
                Some("browse") => {
                    let browse_id = segments.get(1)?.trim();
                    if !is_valid_id_token(browse_id, 6, 128) {
                        return None;
                    }
                    if browse_id.starts_with("MPREb_") {
                        Some(ExternalMusicLink::YouTubeAlbum {
                            browse_id: browse_id.to_string(),
                        })
                    } else if browse_id.starts_with("VL")
                        || browse_id.starts_with("PL")
                        || browse_id.starts_with("OLAK5uy_")
                        || browse_id.starts_with("RDCLAK5uy_")
                    {
                        Some(ExternalMusicLink::YouTubePlaylist {
                            platform: ExternalPlatform::YouTubeMusic,
                            list_id: clean_yt_list_id(browse_id),
                            fallback_video_id: None,
                        })
                    } else {
                        None
                    }
                }
                Some("watch") => {
                    let valid_vid = vid_param.filter(|v| is_valid_id_token(v, 6, 32));
                    if let Some(list_raw) = list_param.filter(|l| is_importable_yt_list_id(l)) {
                        return Some(ExternalMusicLink::YouTubePlaylist {
                            platform,
                            list_id: clean_yt_list_id(&list_raw),
                            fallback_video_id: valid_vid,
                        });
                    }
                    valid_vid.map(|video_id| ExternalMusicLink::YouTubeTrack { platform, video_id })
                }
                Some("shorts" | "embed" | "v" | "live") => {
                    let vid = *segments.get(1)?;
                    is_valid_id_token(vid, 6, 32).then(|| ExternalMusicLink::YouTubeTrack {
                        platform,
                        video_id: vid.to_string(),
                    })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Fast predicate checking whether `input` is a Spotify, YouTube, or YouTube Music URL/URI.
pub fn is_external_music_url(input: &str) -> bool {
    parse_external_music_url(input).is_some()
}

// ── 2A. Keyless Spotify Embed & Fallback Parsers ─────────────────────────────

#[derive(Debug, Deserialize)]
struct SpotifyNextDataDto {
    props: Option<SpotifyPropsDto>,
}

#[derive(Debug, Deserialize)]
struct SpotifyPropsDto {
    #[serde(rename = "pageProps")]
    page_props: Option<SpotifyPagePropsDto>,
}

#[derive(Debug, Deserialize)]
struct SpotifyPagePropsDto {
    state: Option<SpotifyStateDto>,
}

#[derive(Debug, Deserialize)]
struct SpotifyStateDto {
    data: Option<SpotifyDataDto>,
}

#[derive(Debug, Deserialize)]
struct SpotifyDataDto {
    entity: Option<SpotifyEntityDto>,
}

fn deserialize_capped_spotify_tracks<'de, D>(
    deserializer: D,
) -> Result<Vec<SpotifyTrackItemDto>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct CappedTracksVisitor;

    impl<'de> serde::de::Visitor<'de> for CappedTracksVisitor {
        type Value = Vec<SpotifyTrackItemDto>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a Spotify trackList array")
        }

        fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            let cap = seq
                .size_hint()
                .unwrap_or(16)
                .min(MAX_IMPORT_PLAYLIST_TRACKS);
            let mut out = Vec::with_capacity(cap);
            while out.len() < MAX_IMPORT_PLAYLIST_TRACKS {
                let Some(item) = seq.next_element::<SpotifyTrackItemDto>()? else {
                    return Ok(out);
                };
                if item
                    .entity_type
                    .as_deref()
                    .is_some_and(|et| !et.is_empty() && !et.eq_ignore_ascii_case("track"))
                {
                    continue;
                }
                out.push(item);
            }
            while (seq.next_element::<serde::de::IgnoredAny>()?).is_some() {}
            Ok(out)
        }
    }

    deserializer.deserialize_seq(CappedTracksVisitor)
}

#[derive(Debug, Deserialize)]
struct SpotifyEntityDto {
    name: Option<String>,
    title: Option<String>,
    subtitle: Option<String>,
    duration: Option<u64>,
    #[serde(default)]
    artists: Vec<SpotifyNamedDto>,
    #[serde(default)]
    authors: Vec<SpotifyNamedDto>,
    #[serde(rename = "coverArt")]
    cover_art: Option<SpotifyCoverArtDto>,
    #[serde(rename = "visualIdentity")]
    visual_identity: Option<SpotifyVisualIdentityDto>,
    #[serde(
        default,
        rename = "trackList",
        deserialize_with = "deserialize_capped_spotify_tracks"
    )]
    track_list: Vec<SpotifyTrackItemDto>,
}

#[derive(Debug, Deserialize)]
struct SpotifyNamedDto {
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SpotifyCoverArtDto {
    #[serde(default)]
    sources: Vec<SpotifyImageDto>,
}

#[derive(Debug, Deserialize)]
struct SpotifyVisualIdentityDto {
    #[serde(default)]
    image: Vec<SpotifyImageDto>,
}

#[derive(Debug, Deserialize)]
struct SpotifyImageDto {
    url: Option<String>,
    #[serde(default, alias = "maxWidth")]
    width: Option<u32>,
    #[serde(default, alias = "maxHeight")]
    height: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct SpotifyTrackItemDto {
    uri: Option<String>,
    title: Option<String>,
    subtitle: Option<String>,
    duration: Option<u64>,
    #[serde(rename = "entityType")]
    entity_type: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SpotifyOEmbedDto {
    title: Option<String>,
    thumbnail_url: Option<String>,
}

/// Slices the JSON body inside `<script id="__NEXT_DATA__" ...>...</script>` with zero regex.
pub fn extract_spotify_next_data_json(html: &str) -> Option<&str> {
    let id_pos = html
        .find("id=\"__NEXT_DATA__\"")
        .or_else(|| html.find("id='__NEXT_DATA__'"))?;
    let tag_open = html[..id_pos].rfind('<')?;
    if !html[tag_open..]
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("<script"))
    {
        return None;
    }
    let gt_rel = html[id_pos..].find('>')?;
    let json_start = id_pos + gt_rel + 1;
    let end_rel = html[json_start..].find("</script>")?;
    let slice = html[json_start..json_start + end_rel].trim();
    (!slice.is_empty()).then_some(slice)
}

fn pick_best_spotify_image(entity: &SpotifyEntityDto) -> Option<String> {
    let mut best: Option<(u32, String)> = None;
    let candidates = entity
        .visual_identity
        .iter()
        .flat_map(|vi| vi.image.iter())
        .chain(entity.cover_art.iter().flat_map(|ca| ca.sources.iter()));

    for img in candidates {
        let Some(url) = img.url.as_deref().map(str::trim).filter(|u| u.starts_with("https://")) else {
            continue;
        };
        let dim = img.width.or(img.height).unwrap_or(300);
        // Prefer ~220..=360px covers (e.g. 300x300 = 360 KB RGBA) over 640x640 (1.64 MB RGBA) or tiny 64px icons.
        let rank = if (220..=360).contains(&dim) {
            20_000 + dim
        } else if (160..220).contains(&dim) {
            12_000 + dim
        } else if (361..=640).contains(&dim) {
            15_000 - dim
        } else {
            dim.min(5_000)
        };
        if best.as_ref().is_none_or(|(prev, _)| rank > *prev) {
            best = Some((rank, url.to_string()));
        }
    }
    best.map(|(_, u)| u)
}

fn join_spotify_names(items: &[SpotifyNamedDto]) -> Option<String> {
    let names: Vec<String> = items
        .iter()
        .filter_map(|a| a.name.as_deref())
        .map(clean_display_text)
        .filter(|s| !s.is_empty())
        .collect();
    (!names.is_empty()).then(|| names.join(", "))
}

/// Parses Spotify's `__NEXT_DATA__` JSON payload into a clean `ExternalEntity`.
pub fn parse_spotify_embed_json(
    json_str: &str,
    kind: SpotifyKind,
    id: &str,
) -> Result<ExternalEntity, String> {
    let root: SpotifyNextDataDto =
        serde_json::from_str(json_str).map_err(|e| format!("Spotify JSON parse error: {e}"))?;
    let entity = root
        .props
        .and_then(|p| p.page_props)
        .and_then(|pp| pp.state)
        .and_then(|st| st.data)
        .and_then(|d| d.entity)
        .ok_or_else(|| "Missing Spotify entity in embed data".to_string())?;

    let main_title = entity
        .title
        .as_deref()
        .or(entity.name.as_deref())
        .map(clean_display_text)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing Spotify title".to_string())?;

    let cover_url = pick_best_spotify_image(&entity);
    let artist_line = join_spotify_names(&entity.artists)
        .or_else(|| {
            entity
                .subtitle
                .as_deref()
                .map(clean_display_text)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| join_spotify_names(&entity.authors));

    match kind {
        SpotifyKind::Track => Ok(ExternalEntity::Track {
            platform: ExternalPlatform::Spotify,
            track: ExternalTrackMeta {
                title: main_title,
                artist: artist_line.unwrap_or_else(|| "Spotify".to_string()),
                duration_ms: entity.duration.filter(|&d| d > 0),
                artwork_url: cover_url,
                source_id: Some(format!("spotify:track:{id}")),
            },
        }),
        SpotifyKind::Album | SpotifyKind::Playlist => {
            let creator = artist_line.unwrap_or_else(|| "Spotify".to_string());
            let mut tracks =
                Vec::with_capacity(entity.track_list.len().min(MAX_IMPORT_PLAYLIST_TRACKS));
            for item in entity.track_list {
                if tracks.len() >= MAX_IMPORT_PLAYLIST_TRACKS {
                    break;
                }
                if item
                    .entity_type
                    .as_deref()
                    .is_some_and(|et| !et.is_empty() && !et.eq_ignore_ascii_case("track"))
                {
                    continue;
                }
                let Some(t_title) = item
                    .title
                    .as_deref()
                    .map(clean_display_text)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let t_artist = item
                    .subtitle
                    .as_deref()
                    .map(clean_display_text)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| creator.clone());
                tracks.push(ExternalTrackMeta {
                    title: t_title,
                    artist: t_artist,
                    duration_ms: item.duration.filter(|&d| d > 0),
                    artwork_url: cover_url.clone(),
                    source_id: item.uri,
                });
            }
            if tracks.is_empty() {
                return Err("Spotify collection contains no playable tracks".to_string());
            }
            Ok(ExternalEntity::Collection {
                platform: ExternalPlatform::Spotify,
                source_key: format!("spotify:{}:{id}", kind.slug()),
                title: main_title,
                creator,
                is_album: kind == SpotifyKind::Album,
                artwork_url: cover_url,
                tracks,
            })
        }
    }
}

fn extract_meta_content(html: &str, attr_needle: &str) -> Option<String> {
    let pos = html.find(attr_needle)?;
    let tag_start = html[..pos].rfind('<')?;
    let tag_end = pos + html[pos..].find('>')?;
    let tag = &html[tag_start..=tag_end];
    for quote in ["content=\"", "content='"] {
        if let Some(c_idx) = tag.find(quote) {
            let v_start = c_idx + quote.len();
            let q_char = quote.chars().last().unwrap();
            if let Some(v_end) = tag[v_start..].find(q_char) {
                let val = unescape_basic_html(&tag[v_start..v_start + v_end]);
                if !val.is_empty() {
                    return Some(val);
                }
            }
        }
    }
    None
}

fn extract_html_title_tag(html: &str) -> Option<String> {
    let lower_idx = html.find("<title").or_else(|| html.find("<TITLE"))?;
    let gt = lower_idx + html[lower_idx..].find('>')? + 1;
    let close = gt + html[gt..].find("</title>").or_else(|| html[gt..].find("</TITLE>"))?;
    let val = unescape_basic_html(&html[gt..close]);
    (!val.is_empty()).then_some(val)
}

/// Fallback parser for single Spotify tracks using `oembed` + page `<meta property="og:...">` / `<title>`.
pub fn parse_spotify_html_meta_fallback(
    html: &str,
    oembed_title: Option<&str>,
    oembed_thumb: Option<&str>,
) -> Option<ExternalTrackMeta> {
    let og_title = extract_meta_content(html, "property=\"og:title\"")
        .or_else(|| extract_meta_content(html, "name=\"twitter:title\""));
    let og_desc = extract_meta_content(html, "property=\"og:description\"")
        .or_else(|| extract_meta_content(html, "name=\"description\""));
    let og_img = extract_meta_content(html, "property=\"og:image\"");
    let dur_secs = extract_meta_content(html, "name=\"music:duration\"")
        .or_else(|| extract_meta_content(html, "property=\"music:duration\""))
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&s| s > 0);
    let html_title = extract_html_title_tag(html);

    // `<title>Song Name - song and lyrics by Artist | Spotify</title>`
    let mut parsed_artist: Option<String> = None;
    let mut parsed_title = oembed_title
        .map(clean_display_text)
        .filter(|s| !s.is_empty())
        .or(og_title);

    if let Some(ref full_t) = html_title {
        let stripped = full_t.strip_suffix("| Spotify").map(str::trim).unwrap_or(full_t);
        for marker in [
            " - song and lyrics by ",
            " - song by ",
            " - Single by ",
            " – song and lyrics by ",
        ] {
            if let Some((song, art)) = stripped.split_once(marker) {
                if parsed_title.is_none() {
                    let st = clean_display_text(song);
                    if !st.is_empty() {
                        parsed_title = Some(st);
                    }
                }
                let sa = clean_display_text(art);
                if !sa.is_empty() {
                    parsed_artist = Some(sa);
                }
                break;
            }
        }
    }

    // `<meta property="og:description" content="The Weeknd · Song · 2020">`
    if parsed_artist.is_none() {
        parsed_artist = og_desc
            .as_deref()
            .and_then(|desc| desc.split_once(" · "))
            .map(|(first, _)| clean_display_text(first))
            .filter(|cand| !cand.is_empty() && !cand.starts_with("Listen to "));
    }

    let title = parsed_title?;
    let artwork_url = oembed_thumb
        .map(str::trim)
        .filter(|u| u.starts_with("https://"))
        .map(str::to_string)
        .or(og_img);

    Some(ExternalTrackMeta {
        title,
        artist: parsed_artist.unwrap_or_else(|| "Spotify".to_string()),
        duration_ms: dur_secs.map(|s| s * 1000),
        artwork_url,
        source_id: None,
    })
}

// ── 2B. Keyless YouTube Music & YouTube InnerTube Parsers ────────────────────

/// Parses `"3:55"` or `"1:02:15"` into milliseconds.
pub fn parse_colon_duration_ms(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if !trimmed.contains(':') {
        return None;
    }
    let mut total_secs: u64 = 0;
    let mut count = 0usize;
    for part in trimmed.split(':') {
        let n = part.trim().parse::<u64>().ok()?;
        if count > 0 && n >= 60 {
            return None;
        }
        total_secs = total_secs.checked_mul(60)?.checked_add(n)?;
        count += 1;
        if count > 3 {
            return None;
        }
    }
    (count >= 2 && total_secs > 0).then_some(total_secs * 1000)
}

fn strip_video_noise_suffixes(raw: &str) -> String {
    let mut cur = clean_display_text(raw);
    let noise_tags = [
        "(official music video)",
        "[official music video]",
        "(official video)",
        "[official video]",
        "(official audio)",
        "[official audio]",
        "(official lyric video)",
        "[official lyric video]",
        "(lyric video)",
        "[lyric video]",
        "(lyrics)",
        "[lyrics]",
        "(visualizer)",
        "[visualizer]",
        "(mv official)",
        "[mv official]",
        "(official mv)",
        "[official mv]",
        "(m/v)",
        "[m/v]",
        "(hd)",
        "[hd]",
        "(4k)",
        "[4k]",
    ];
    loop {
        let mut trimmed_any = false;
        for tag in noise_tags {
            if cur.len() > tag.len() + 1
                && cur.as_bytes()[cur.len() - tag.len()..].eq_ignore_ascii_case(tag.as_bytes())
            {
                cur.truncate(cur.len() - tag.len());
                cur = clean_display_text(&cur);
                trimmed_any = true;
                break;
            }
        }
        if !trimmed_any {
            break;
        }
    }
    cur
}

/// Cleans YouTube `title` + channel `author_name` (`- Topic`, `VEVO`, `"Artist - Song"` splits).
pub fn clean_youtube_title_and_artist(raw_title: &str, raw_author: &str) -> (String, String) {
    let title_clean = strip_video_noise_suffixes(raw_title);
    let mut author = clean_display_text(raw_author);
    if let Some(stripped) = author.strip_suffix(" - Topic") {
        author = clean_display_text(stripped);
    }

    for sep in [" - ", " – ", " — "] {
        if let Some((left, right)) = title_clean.split_once(sep) {
            let l = clean_display_text(left);
            let r = strip_video_noise_suffixes(right);
            if !l.is_empty() && !r.is_empty() {
                let author_low = fold_search_text(&author);
                let left_low = fold_search_text(&l);
                let author_is_vevo_or_empty = author.is_empty()
                    || author.to_ascii_lowercase().ends_with("vevo")
                    || author_low.replace(' ', "") == left_low.replace(' ', "");
                if author_is_vevo_or_empty {
                    return (r, l);
                }
            }
        }
    }

    if author.to_ascii_lowercase().ends_with("vevo") && author.len() > 4 {
        author.truncate(author.len() - 4);
        author = clean_display_text(&author);
    }
    let final_title = if title_clean.is_empty() {
        clean_display_text(raw_title)
    } else {
        title_clean
    };
    let final_artist = if author.is_empty() {
        "YouTube".to_string()
    } else {
        author
    };
    (final_title, final_artist)
}

fn runs_concat(val: &serde_json::Value) -> Option<String> {
    if let Some(simple) = val.get("simpleText").and_then(serde_json::Value::as_str) {
        let c = clean_display_text(simple);
        if !c.is_empty() {
            return Some(c);
        }
    }
    if let Some(content) = val.get("content").and_then(serde_json::Value::as_str) {
        let c = clean_display_text(content);
        if !c.is_empty() {
            return Some(c);
        }
    }
    let runs = val.get("runs")?.as_array()?;
    let mut buf = String::new();
    for r in runs {
        if let Some(t) = r.get("text").and_then(serde_json::Value::as_str) {
            buf.push_str(t);
        }
    }
    let c = clean_display_text(&buf);
    (!c.is_empty()).then_some(c)
}

fn pick_thumbnail_from_array(arr: &[serde_json::Value]) -> Option<String> {
    let mut best: Option<(u64, &str)> = None;
    for item in arr {
        let Some(url) = item
            .get("url")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|u| u.starts_with("https://"))
        else {
            continue;
        };
        let w = item.get("width").and_then(serde_json::Value::as_u64).unwrap_or(300);
        let rank = if (220..=360).contains(&w) {
            20_000 + w
        } else if (160..220).contains(&w) {
            12_000 + w
        } else if (361..=720).contains(&w) {
            18_000 - w
        } else {
            w.min(5_000)
        };
        if best.as_ref().is_none_or(|(prev, _)| rank > *prev) {
            best = Some((rank, url));
        }
    }
    best.and_then(|(_, u)| {
        if u.contains("googleusercontent.com/") {
            upgrade_ytm_thumbnail_url(u)
        } else {
            Some(u.to_string())
        }
    })
}

fn pick_yt_thumbnail(node: &serde_json::Value) -> Option<String> {
    if let Some(arr) = node
        .pointer("/musicThumbnailRenderer/thumbnail/thumbnails")
        .or_else(|| node.pointer("/thumbnail/thumbnails"))
        .or_else(|| node.get("thumbnails"))
        .or_else(|| node.pointer("/thumbnailViewModel/image/sources"))
        .or_else(|| node.pointer("/image/sources"))
        .and_then(serde_json::Value::as_array)
    {
        return pick_thumbnail_from_array(arr);
    }
    None
}

fn collect_objects_by_key<'a>(
    node: &'a serde_json::Value,
    target_key: &str,
    out: &mut Vec<&'a serde_json::Value>,
) {
    match node {
        serde_json::Value::Object(map) => {
            if let Some(found) = map.get(target_key) {
                out.push(found);
            }
            for v in map.values() {
                collect_objects_by_key(v, target_key, out);
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                collect_objects_by_key(item, target_key, out);
            }
        }
        _ => {}
    }
}

fn looks_like_metric_or_year(s: &str) -> bool {
    let low = s.trim().to_ascii_lowercase();
    if low.is_empty()
        || matches!(
            low.as_str(),
            "playlist" | "album" | "single" | "ep" | "auto-playlist" | "song" | "video" | "•"
        )
    {
        return true;
    }
    if low.len() == 4 && low.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    low.ends_with(" plays")
        || low.ends_with(" views")
        || low.ends_with(" songs")
        || low.ends_with(" tracks")
        || low.ends_with(" likes")
        || low.ends_with(" subscribers")
        || parse_colon_duration_ms(&low).is_some()
}

fn extract_ytm_item_artist(flex_cols: &[serde_json::Value], is_album: bool) -> Option<String> {
    // 1. Prefer explicit artist/channel browseEndpoint runs across columns 1..N
    for col in flex_cols.iter().skip(1) {
        let Some(runs) = col
            .pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
            .and_then(serde_json::Value::as_array)
        else {
            continue;
        };
        let mut artist_names = Vec::new();
        for r in runs {
            let page_type = r
                .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if matches!(
                page_type,
                "MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL"
            ) {
                if let Some(name) = r
                    .get("text")
                    .and_then(serde_json::Value::as_str)
                    .map(clean_display_text)
                    .filter(|s| !s.is_empty())
                {
                    artist_names.push(name);
                }
            }
        }
        if !artist_names.is_empty() {
            return Some(artist_names.join(", "));
        }
    }

    // 2. Otherwise inspect column 1 text before `" • "` if it isn't a play count or album title
    if is_album {
        return None;
    }
    let runs = flex_cols
        .get(1)?
        .pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")?
        .as_array()?;
    let mut parts = String::new();
    for r in runs {
        let t = r.get("text").and_then(serde_json::Value::as_str).unwrap_or("");
        if t.contains('•') {
            break;
        }
        parts.push_str(t);
    }
    let cleaned = clean_display_text(&parts);
    (!cleaned.is_empty() && !looks_like_metric_or_year(&cleaned)).then_some(cleaned)
}

/// Parses a YouTube Music InnerTube `WEB_REMIX` `/youtubei/v1/browse` response.
pub fn parse_ytm_browse_json(
    v: &serde_json::Value,
    platform: ExternalPlatform,
    id_key: &str,
    force_album: bool,
) -> Option<ExternalEntity> {
    let mut headers = Vec::new();
    for key in [
        "musicResponsiveHeaderRenderer",
        "musicDetailHeaderRenderer",
        "musicEditablePlaylistDetailHeaderRenderer",
    ] {
        collect_objects_by_key(v, key, &mut headers);
    }

    let mut pl_title = None;
    let mut creator = None;
    let mut cover_url = None;
    let mut is_album = force_album || id_key.starts_with("MPREb_") || id_key.starts_with("OLAK5uy_");

    for hdr in headers {
        let inner = hdr.get("header").and_then(|h| h.get("musicResponsiveHeaderRenderer")).unwrap_or(hdr);
        if pl_title.is_none() {
            pl_title = inner.get("title").and_then(runs_concat);
        }
        if cover_url.is_none() {
            cover_url = inner.get("thumbnail").and_then(pick_yt_thumbnail);
        }
        if creator.is_none() {
            creator = inner.get("straplineTextOne").and_then(runs_concat);
        }
        if let Some(sub_runs) = inner
            .pointer("/subtitle/runs")
            .and_then(serde_json::Value::as_array)
        {
            for r in sub_runs {
                if let Some(txt) = r.get("text").and_then(serde_json::Value::as_str) {
                    let clean = clean_display_text(txt);
                    if matches!(clean.to_ascii_lowercase().as_str(), "album" | "ep" | "single") {
                        is_album = true;
                    } else if creator.is_none() && !looks_like_metric_or_year(&clean) {
                        creator = Some(clean);
                    }
                }
            }
        }
    }

    let creator_str = creator.unwrap_or_else(|| platform.display_name().to_string());
    let mut item_nodes = Vec::new();
    collect_objects_by_key(v, "musicResponsiveListItemRenderer", &mut item_nodes);

    let mut tracks = Vec::with_capacity(item_nodes.len().min(MAX_IMPORT_PLAYLIST_TRACKS));
    let mut seen_vids = HashSet::new();
    for item in item_nodes {
        if tracks.len() >= MAX_IMPORT_PLAYLIST_TRACKS {
            break;
        }
        let flex_cols = item
            .get("flexColumns")
            .and_then(serde_json::Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let Some(raw_title) = flex_cols
            .first()
            .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
            .and_then(runs_concat)
        else {
            continue;
        };

        let video_id = item
            .pointer("/playlistItemData/videoId")
            .or_else(|| {
                flex_cols.first().and_then(|c| {
                    c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint/watchEndpoint/videoId")
                })
            })
            .or_else(|| {
                item.pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId")
            })
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        if video_id
            .as_ref()
            .is_some_and(|vid| !seen_vids.insert(vid.clone()))
        {
            continue;
        }

        let item_artist = extract_ytm_item_artist(flex_cols, is_album)
            .unwrap_or_else(|| creator_str.clone());

        let duration_ms = item
            .pointer("/fixedColumns/0/musicResponsiveListItemFixedColumnRenderer/text")
            .and_then(runs_concat)
            .and_then(|s| parse_colon_duration_ms(&s))
            .or_else(|| {
                flex_cols
                    .iter()
                    .skip(1)
                    .filter_map(|c| {
                        c.pointer("/musicResponsiveListItemFlexColumnRenderer/text")
                            .and_then(runs_concat)
                    })
                    .find_map(|s| parse_colon_duration_ms(&s))
            });

        let item_art = item
            .get("thumbnail")
            .and_then(pick_yt_thumbnail)
            .or_else(|| {
                if is_album {
                    cover_url.clone()
                } else {
                    video_id
                        .as_deref()
                        .map(|vid| format!("https://i.ytimg.com/vi/{vid}/hqdefault.jpg"))
                }
            })
            .or_else(|| cover_url.clone());

        tracks.push(ExternalTrackMeta {
            title: strip_video_noise_suffixes(&raw_title),
            artist: item_artist,
            duration_ms,
            artwork_url: item_art,
            source_id: video_id,
        });
    }

    if tracks.is_empty() {
        return None;
    }

    let final_cover = cover_url.or_else(|| tracks.first().and_then(|t| t.artwork_url.clone()));
    Some(ExternalEntity::Collection {
        platform,
        source_key: format!("yt:{id_key}"),
        title: pl_title.unwrap_or_else(|| "Imported Playlist".to_string()),
        creator: creator_str,
        is_album,
        artwork_url: final_cover,
        tracks,
    })
}

/// Parses a standard YouTube `WEB` `/youtubei/v1/browse` response, supporting BOTH
/// `playlistVideoListRenderer -> playlistVideoRenderer` AND 2026 `lockupViewModel` items.
pub fn parse_yt_web_browse_json(
    v: &serde_json::Value,
    platform: ExternalPlatform,
    list_id: &str,
) -> Option<ExternalEntity> {
    let mut pl_title = v
        .pointer("/metadata/playlistMetadataRenderer/title")
        .and_then(serde_json::Value::as_str)
        .map(clean_display_text)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            v.pointer("/header/playlistHeaderRenderer/title")
                .and_then(runs_concat)
        })
        .or_else(|| {
            v.pointer("/header/pageHeaderRenderer/pageTitle")
                .and_then(serde_json::Value::as_str)
                .map(clean_display_text)
                .filter(|s| !s.is_empty())
        });

    let creator = v
        .pointer("/header/playlistHeaderRenderer/ownerText")
        .and_then(runs_concat)
        .or_else(|| {
            v.pointer("/header/pageHeaderRenderer/content/pageHeaderViewModel/metadata/contentMetadataViewModel/metadataRows/0/metadataParts/0/avatarStack/avatarStackViewModel/text/content")
                .and_then(serde_json::Value::as_str)
                .map(|s| s.strip_prefix("by ").unwrap_or(s))
                .map(clean_display_text)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| platform.display_name().to_string());

    let mut tracks = Vec::new();
    let mut seen = HashSet::new();

    // Path A: Classic `playlistVideoRenderer`
    let mut pvrs = Vec::new();
    collect_objects_by_key(v, "playlistVideoRenderer", &mut pvrs);
    for pvr in pvrs {
        if tracks.len() >= MAX_IMPORT_PLAYLIST_TRACKS {
            break;
        }
        let Some(vid) = pvr
            .get("videoId")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if !seen.insert(vid.to_string()) {
            continue;
        }
        let Some(raw_title) = pvr.get("title").and_then(runs_concat) else {
            continue;
        };
        let raw_author = pvr
            .get("shortBylineText")
            .or_else(|| pvr.get("longBylineText"))
            .and_then(runs_concat)
            .unwrap_or_default();
        let (title, artist) = clean_youtube_title_and_artist(&raw_title, &raw_author);
        let duration_ms = pvr
            .get("lengthSeconds")
            .and_then(|ls| {
                ls.as_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .or_else(|| ls.as_u64())
            })
            .filter(|&s| s > 0)
            .map(|s| s * 1000)
            .or_else(|| {
                pvr.get("lengthText")
                    .and_then(runs_concat)
                    .and_then(|s| parse_colon_duration_ms(&s))
            });
        let artwork_url = pvr
            .get("thumbnail")
            .and_then(pick_yt_thumbnail)
            .or_else(|| Some(format!("https://i.ytimg.com/vi/{vid}/hqdefault.jpg")));

        tracks.push(ExternalTrackMeta {
            title,
            artist,
            duration_ms,
            artwork_url,
            source_id: Some(vid.to_string()),
        });
    }

    // Path B: Modern YouTube `lockupViewModel` (`LOCKUP_CONTENT_TYPE_VIDEO`)
    if tracks.is_empty() {
        let mut lvms = Vec::new();
        collect_objects_by_key(v, "lockupViewModel", &mut lvms);
        for lvm in lvms {
            if tracks.len() >= MAX_IMPORT_PLAYLIST_TRACKS {
                break;
            }
            let ctype = lvm
                .get("contentType")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("LOCKUP_CONTENT_TYPE_VIDEO");
            if ctype != "LOCKUP_CONTENT_TYPE_VIDEO" {
                continue;
            }
            let Some(vid) = lvm
                .get("contentId")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if !seen.insert(vid.to_string()) {
                continue;
            }
            let Some(raw_title) = lvm
                .pointer("/metadata/lockupMetadataViewModel/title")
                .and_then(runs_concat)
            else {
                continue;
            };
            let raw_author = lvm
                .pointer("/metadata/lockupMetadataViewModel/metadata/contentMetadataViewModel/metadataRows/0/metadataParts/0/text")
                .and_then(runs_concat)
                .unwrap_or_default();
            let (title, artist) = clean_youtube_title_and_artist(&raw_title, &raw_author);

            let mut badge_nodes = Vec::new();
            if let Some(ci) = lvm.get("contentImage") {
                collect_objects_by_key(ci, "thumbnailBadgeViewModel", &mut badge_nodes);
            }
            let duration_ms = badge_nodes
                .into_iter()
                .filter_map(|b| b.get("text").and_then(serde_json::Value::as_str))
                .find_map(parse_colon_duration_ms);

            let artwork_url = lvm
                .get("contentImage")
                .and_then(pick_yt_thumbnail)
                .or_else(|| Some(format!("https://i.ytimg.com/vi/{vid}/hqdefault.jpg")));

            tracks.push(ExternalTrackMeta {
                title,
                artist,
                duration_ms,
                artwork_url,
                source_id: Some(vid.to_string()),
            });
        }
    }

    if tracks.is_empty() {
        return None;
    }

    if pl_title.is_none() {
        pl_title = Some("YouTube Playlist".to_string());
    }
    let cover_url = tracks.first().and_then(|t| t.artwork_url.clone());

    Some(ExternalEntity::Collection {
        platform,
        source_key: format!("yt:{list_id}"),
        title: pl_title.unwrap(),
        creator,
        is_album: list_id.starts_with("OLAK5uy_"),
        artwork_url: cover_url,
        tracks,
    })
}

/// Parses a single video's metadata from YouTube Music InnerTube `/youtubei/v1/next`.
pub fn parse_ytm_next_track_json(
    v: &serde_json::Value,
    video_id: &str,
) -> Option<ExternalTrackMeta> {
    let mut panels = Vec::new();
    collect_objects_by_key(v, "playlistPanelVideoRenderer", &mut panels);
    let chosen = panels
        .iter()
        .copied()
        .find(|p| p.get("videoId").and_then(serde_json::Value::as_str) == Some(video_id))
        .or_else(|| {
            panels
                .iter()
                .copied()
                .find(|p| p.get("selected").and_then(serde_json::Value::as_bool) == Some(true))
        })
        .or_else(|| panels.first().copied())?;

    let raw_title = chosen.get("title").and_then(runs_concat)?;
    let raw_author = chosen
        .get("shortBylineText")
        .and_then(runs_concat)
        .or_else(|| {
            let runs = chosen.pointer("/longBylineText/runs")?.as_array()?;
            let mut s = String::new();
            for r in runs {
                let t = r.get("text").and_then(serde_json::Value::as_str).unwrap_or("");
                if t.contains('•') {
                    break;
                }
                s.push_str(t);
            }
            let c = clean_display_text(&s);
            (!c.is_empty()).then_some(c)
        })
        .unwrap_or_default();

    let (title, artist) = clean_youtube_title_and_artist(&raw_title, &raw_author);
    let duration_ms = chosen
        .get("lengthText")
        .and_then(runs_concat)
        .and_then(|s| parse_colon_duration_ms(&s));
    let artwork_url = chosen
        .get("thumbnail")
        .and_then(pick_yt_thumbnail)
        .or_else(|| Some(format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg")));

    Some(ExternalTrackMeta {
        title,
        artist,
        duration_ms,
        artwork_url,
        source_id: Some(video_id.to_string()),
    })
}

#[derive(Debug, Deserialize)]
struct YouTubeOEmbedDto {
    title: Option<String>,
    author_name: Option<String>,
    thumbnail_url: Option<String>,
}

// ── 3. Bounded Anti-Cover Candidate Matcher + Unified 320-Entry LRU Cache ────

const HEAVY_DERIVATIVE_TERMS: &[&str] = &[
    "cover",
    "karaoke",
    "nhac song",
    "organ",
    "beat",
    "beat chuan",
    "instrumental",
    "backing track",
    "off vocal",
    "no vocal",
    "no vocals",
    "vocal off",
    "inst",
    "nhac nen",
    "nhac khong loi",
    "khong loi",
    "tach loi",
    "nhac dem",
    "guitar dem",
    "guitar cover",
    "guitar solo",
    "piano",
    "piano ver",
    "piano cover",
    "piano solo",
    "sao truc",
    "kalimba",
    "ai cover",
    "parody",
    "ringtone",
    "nhac chuong",
    "8d",
    "1 hour",
    "full album",
    "nonstop",
    "megamix",
    "mashup",
];

const ALT_VERSION_TERMS: &[&str] = &[
    "sped up",
    "slowed",
    "nightcore",
    "reverb",
    "bootleg",
    "remix",
    "live",
    "acoustic",
    "demo",
    "lofi",
    "lo fi",
];

fn significant_tokens(folded: &str) -> Vec<&str> {
    folded
        .split_whitespace()
        .filter(|w| {
            w.len() >= 2
                && !matches!(
                    *w,
                    "feat" | "ft" | "with" | "and" | "the" | "official" | "audio" | "video" | "mv"
                )
        })
        .collect()
}

struct PreparedImportTarget {
    target_title: String,
    target_artist: String,
    artist_title_concat: String,
    title_artist_concat: String,
    heavy_allowed_mask: u64,
    alt_allowed_mask: u16,
    duration_ms: Option<u64>,
}

impl PreparedImportTarget {
    fn new(meta: &ExternalTrackMeta) -> Self {
        let target_title = fold_search_text(&strip_video_noise_suffixes(&meta.title));
        let target_artist = fold_search_text(&meta.artist);
        let artist_title_concat = format!("{target_artist} {target_title}");
        let title_artist_concat = format!("{target_title} {target_artist}");

        let mut heavy_allowed_mask = 0u64;
        for (i, &term) in HEAVY_DERIVATIVE_TERMS.iter().enumerate() {
            if contains_whole_phrase(&target_title, term)
                || contains_whole_phrase(&target_artist, term)
            {
                heavy_allowed_mask |= 1u64 << i;
            }
        }
        let mut alt_allowed_mask = 0u16;
        for (i, &term) in ALT_VERSION_TERMS.iter().enumerate() {
            if contains_whole_phrase(&target_title, term) {
                alt_allowed_mask |= 1u16 << i;
            }
        }

        Self {
            target_title,
            target_artist,
            artist_title_concat,
            title_artist_concat,
            heavy_allowed_mask,
            alt_allowed_mask,
            duration_ms: meta.duration_ms,
        }
    }
}

fn score_import_candidate_prepared(
    prep: &PreparedImportTarget,
    target_tokens: &[&str],
    artist_tokens: &[&str],
    candidate: &Track,
) -> f32 {
    if prep.target_title.is_empty() {
        return -200.0;
    }
    let cand_title = fold_search_text(&strip_video_noise_suffixes(&candidate.title));
    if cand_title.is_empty() {
        return -200.0;
    }
    let cand_artist = fold_search_text(&candidate.artist);

    let mut score = 0.0_f32;

    // 1. Penalize 30s Go+ previews or truncated snippets
    let is_30s_snip = (29_500..=30_500).contains(&candidate.duration_ms);
    if candidate.is_go_plus || is_30s_snip {
        score -= 120.0;
    }
    if prep.duration_ms.is_some_and(|d| d >= 60_000)
        && candidate.duration_ms > 0
        && candidate.duration_ms < 35_000
    {
        score -= 95.0;
    }

    // 2. Anti-cover / karaoke / nhạc sống / beat / DJ-set penalties (when not in original title)
    for (i, &term) in HEAVY_DERIVATIVE_TERMS.iter().enumerate() {
        if (prep.heavy_allowed_mask & (1u64 << i)) == 0
            && (contains_whole_phrase(&cand_title, term)
                || contains_whole_phrase(&cand_artist, term))
        {
            score -= 95.0;
        }
    }

    for (i, &term) in ALT_VERSION_TERMS.iter().enumerate() {
        if (prep.alt_allowed_mask & (1u16 << i)) == 0 && contains_whole_phrase(&cand_title, term) {
            score -= 30.0;
        }
    }

    // 3. Title token similarity & exact match
    let cand_title_tokens: HashSet<&str> = cand_title.split_whitespace().collect();
    if cand_title == prep.target_title
        || cand_title == prep.artist_title_concat
        || cand_title == prep.title_artist_concat
    {
        score += 48.0;
    } else if cand_title.contains(&prep.target_title) {
        score += 34.0;
    }

    if !target_tokens.is_empty() {
        let matched = target_tokens
            .iter()
            .filter(|t| cand_title_tokens.contains(**t))
            .count();
        let recall = matched as f32 / target_tokens.len() as f32;
        if matched == 0 {
            score -= 55.0;
        } else {
            score += recall * 34.0;
        }
    }

    // 4. Artist token matching (uploader OR embedded `"Artist - Title"` in SoundCloud title)
    if !artist_tokens.is_empty()
        && !matches!(
            prep.target_artist.as_str(),
            "spotify" | "youtube" | "youtube music" | "unknown" | "various artists"
        )
    {
        let cand_artist_set: HashSet<&str> = cand_artist.split_whitespace().collect();
        let uploader_hits = artist_tokens
            .iter()
            .filter(|t| cand_artist_set.contains(**t))
            .count();
        let title_hits = artist_tokens
            .iter()
            .filter(|t| cand_title_tokens.contains(**t))
            .count();

        if cand_artist == prep.target_artist || cand_artist.contains(&prep.target_artist) {
            score += 30.0;
        } else if uploader_hits > 0 {
            score += (uploader_hits as f32 / artist_tokens.len() as f32) * 24.0;
        } else if title_hits > 0 {
            score += (title_hits as f32 / artist_tokens.len() as f32) * 16.0;
        } else {
            score -= 18.0;
        }
    }

    // 5. Duration proximity (`±5s` official studio master match)
    if let Some(target_ms) = prep.duration_ms.filter(|&d| d > 0 && candidate.duration_ms > 0) {
        let diff_ms = candidate.duration_ms.abs_diff(target_ms);
        if diff_ms <= 2_500 {
            score += 34.0;
        } else if diff_ms <= 5_000 {
            score += 28.0;
        } else if diff_ms <= 12_000 {
            score += 14.0;
        } else if diff_ms <= 25_000 {
            score += 2.0;
        } else if diff_ms > 120_000 {
            score -= 80.0;
        } else if diff_ms > 45_000 {
            score -= 28.0;
        }
    }

    score
}

/// Scores a SoundCloud `Track` candidate against an imported `(title, artist, duration_ms)`,
/// heavily penalizing covers, karaoke, nhạc sống, beats, unrequested remixes/sped-up edits,
/// and 30s Go+ previews while rewarding `±5s` duration and artist-token alignment.
#[cfg_attr(not(test), allow(dead_code))]
pub fn score_import_candidate(meta: &ExternalTrackMeta, candidate: &Track) -> f32 {
    let prep = PreparedImportTarget::new(meta);
    let target_tokens = significant_tokens(&prep.target_title);
    let artist_tokens = significant_tokens(&prep.target_artist);
    score_import_candidate_prepared(&prep, &target_tokens, &artist_tokens, candidate)
}

/// Preserves clean Spotify/YouTube `title`, `artist`, and `artwork_url` on a matched SoundCloud `Track`.
pub fn apply_external_metadata(mut sc_track: Track, meta: &ExternalTrackMeta) -> Track {
    let clean_title = clean_display_text(&meta.title);
    if !clean_title.is_empty() {
        sc_track.title = clean_title;
    }
    let clean_artist = clean_display_text(&meta.artist);
    if !clean_artist.is_empty()
        && !matches!(
            clean_artist.to_ascii_lowercase().as_str(),
            "spotify" | "youtube" | "youtube music" | "unknown"
        )
    {
        sc_track.artist = clean_artist;
    }
    if let Some(art) = meta.artwork_url.as_deref().filter(|a| !a.trim().is_empty()) {
        sc_track.artwork_url = Some(art.to_string());
    }
    sc_track
}

/// Selects the highest-scoring playable SoundCloud `Track` for `meta` and applies clean metadata.
pub fn pick_best_import_candidate(
    meta: &ExternalTrackMeta,
    candidates: Vec<Track>,
) -> Option<Track> {
    if candidates.is_empty() {
        return None;
    }
    let prep = PreparedImportTarget::new(meta);
    let target_tokens = significant_tokens(&prep.target_title);
    let artist_tokens = significant_tokens(&prep.target_artist);
    let mut best: Option<(f32, Track)> = None;
    for cand in candidates {
        let sc = score_import_candidate_prepared(&prep, &target_tokens, &artist_tokens, &cand);
        if sc <= -35.0 {
            continue;
        }
        if best.as_ref().is_none_or(|(prev, _)| sc > *prev) {
            best = Some((sc, cand));
        }
    }
    best.map(|(_, t)| apply_external_metadata(t, meta))
}

fn primary_artist_for_query(artist: &str) -> &str {
    let first = artist
        .split([',', '&', ';'])
        .next()
        .map(str::trim)
        .unwrap_or("");
    if matches!(
        first.to_ascii_lowercase().as_str(),
        "spotify" | "youtube" | "youtube music" | "unknown" | "various artists"
    ) {
        ""
    } else {
        first
    }
}

// ── Network Extractors & SoundCloud Resolver on `SoundCloudClient` ───────────

impl SoundCloudClient {
    /// Extracts a Spotify track, album, or playlist via `open.spotify.com/embed/{kind}/{id}`
    /// (`__NEXT_DATA__`, capped at `<= 1 MB`), with `oembed` + `<head>` (`<= 96 KB`) fallback for single tracks.
    pub async fn fetch_spotify_entity(
        &self,
        kind: SpotifyKind,
        id: &str,
    ) -> Result<ExternalEntity, String> {
        let embed_url = format!("https://open.spotify.com/embed/{}/{id}", kind.slug());
        let embed_res = self
            .media_http
            .get(&embed_url)
            .header(
                ACCEPT,
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
            .header(REFERER, "https://open.spotify.com/")
            .timeout(Duration::from_secs(8))
            .send()
            .await;

        let last_err = match embed_res {
            Ok(resp) if resp.status().is_success() => {
                match read_response_bytes_capped(resp, MAX_SPOTIFY_EMBED_HTML_BYTES).await {
                    Ok(bytes) => {
                        let html = String::from_utf8_lossy(&bytes);
                        if let Some(json_slice) = extract_spotify_next_data_json(&html) {
                            match parse_spotify_embed_json(json_slice, kind, id) {
                                Ok(ent) => return Ok(ent),
                                Err(e) => e,
                            }
                        } else {
                            "Spotify embed page missing __NEXT_DATA__".to_string()
                        }
                    }
                    Err(e) => e,
                }
            }
            Ok(resp) => format!("Spotify embed HTTP {}", resp.status()),
            Err(e) => format!("Spotify network error: {e}"),
        };

        let fallback_track = if kind == SpotifyKind::Track {
            self.fetch_spotify_track_fallback(id).await.ok()
        } else {
            None
        };
        if let Some(track) = fallback_track {
            return Ok(ExternalEntity::Track {
                platform: ExternalPlatform::Spotify,
                track,
            });
        }

        Err(if last_err.is_empty() {
            "Could not load Spotify link".to_string()
        } else {
            last_err
        })
    }

    async fn fetch_spotify_track_fallback(&self, id: &str) -> Result<ExternalTrackMeta, String> {
        let track_url = format!("https://open.spotify.com/track/{id}");
        let enc_url = urlencoding::encode(&track_url);
        let oembed_url = format!("https://open.spotify.com/oembed?url={enc_url}");

        let (oembed_res, page_res) = tokio::join!(
            self.media_http
                .get(&oembed_url)
                .header(ACCEPT, "application/json")
                .timeout(Duration::from_secs(6))
                .send(),
            self.media_http
                .get(&track_url)
                .header(ACCEPT, "text/html,application/xhtml+xml")
                .timeout(Duration::from_secs(6))
                .send(),
        );

        let mut oembed_title: Option<String> = None;
        let mut oembed_thumb: Option<String> = None;
        if let Ok(resp) = oembed_res {
            let ok_dto = if resp.status().is_success() {
                read_response_bytes_capped(resp, 64 * 1024)
                    .await
                    .ok()
                    .and_then(|b| serde_json::from_slice::<SpotifyOEmbedDto>(&b).ok())
            } else {
                None
            };
            if let Some(dto) = ok_dto {
                oembed_title = dto.title;
                oembed_thumb = dto.thumbnail_url;
            }
        }

        let html = match page_res {
            Ok(resp) if resp.status().is_success() => {
                read_html_head_bounded(resp, MAX_SPOTIFY_HEAD_HTML_BYTES).await
            }
            _ => String::new(),
        };

        let mut meta = parse_spotify_html_meta_fallback(
            &html,
            oembed_title.as_deref(),
            oembed_thumb.as_deref(),
        )
        .ok_or_else(|| "Spotify track fallback metadata unavailable".to_string())?;
        meta.source_id = Some(format!("spotify:track:{id}"));
        Ok(meta)
    }

    async fn post_innertube_json(
        &self,
        endpoint: &str,
        origin: &'static str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        self.post_innertube_slim_json(endpoint, origin, origin == YTM_ORIGIN, body)
            .await
    }

    async fn fetch_youtube_oembed_track(
        &self,
        video_id: &str,
    ) -> Result<ExternalTrackMeta, String> {
        let watch_url = format!("https://www.youtube.com/watch?v={video_id}");
        let oembed_url = format!(
            "https://www.youtube.com/oembed?url={}&format=json",
            urlencoding::encode(&watch_url)
        );
        let resp = self
            .media_http
            .get(&oembed_url)
            .header(ACCEPT, "application/json")
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .map_err(|e| format!("YouTube oembed error: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("YouTube video unavailable (HTTP {})", resp.status()));
        }
        let bytes = read_response_bytes_capped(resp, 64 * 1024).await?;
        let dto: YouTubeOEmbedDto = serde_json::from_slice(&bytes)
            .map_err(|e| format!("YouTube oembed JSON error: {e}"))?;
        let raw_title = dto
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "Missing YouTube video title".to_string())?;
        let (title, artist) =
            clean_youtube_title_and_artist(raw_title, dto.author_name.as_deref().unwrap_or(""));
        let artwork_url = dto
            .thumbnail_url
            .filter(|u| u.starts_with("https://"))
            .or_else(|| Some(format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg")));

        Ok(ExternalTrackMeta {
            title,
            artist,
            duration_ms: None,
            artwork_url,
            source_id: Some(video_id.to_string()),
        })
    }

    async fn fetch_ytm_next_single_track(&self, video_id: &str) -> Option<ExternalTrackMeta> {
        let ytm_body = serde_json::json!({
            "context": {
                "client": {
                    "clientName": "WEB_REMIX",
                    "clientVersion": "1.20250101.01.00",
                    "hl": "en",
                    "gl": "US"
                }
            },
            "videoId": video_id
        });
        self.post_innertube_json(
            "https://music.youtube.com/youtubei/v1/next?prettyPrint=false",
            YTM_ORIGIN,
            &ytm_body,
        )
        .await
        .ok()
        .and_then(|val| parse_ytm_next_track_json(&val, video_id))
    }

    async fn fetch_youtube_single_track(
        &self,
        platform: ExternalPlatform,
        video_id: &str,
    ) -> Result<ExternalEntity, String> {
        if platform == ExternalPlatform::YouTube {
            if let Ok(track) = self.fetch_youtube_oembed_track(video_id).await {
                return Ok(ExternalEntity::Track { platform, track });
            }
            if let Some(track) = self.fetch_ytm_next_single_track(video_id).await {
                return Ok(ExternalEntity::Track { platform, track });
            }
            return Err("YouTube video unavailable".to_string());
        }

        if let Some(track) = self.fetch_ytm_next_single_track(video_id).await {
            return Ok(ExternalEntity::Track { platform, track });
        }
        let track = self.fetch_youtube_oembed_track(video_id).await?;
        Ok(ExternalEntity::Track { platform, track })
    }

    /// Extracts a YouTube or YouTube Music playlist, album, or single track without API keys.
    pub async fn fetch_youtube_entity(
        &self,
        link: &ExternalMusicLink,
    ) -> Result<ExternalEntity, String> {
        match link {
            ExternalMusicLink::YouTubeTrack { platform, video_id } => {
                self.fetch_youtube_single_track(*platform, video_id).await
            }
            ExternalMusicLink::YouTubeAlbum { browse_id } => {
                let body = serde_json::json!({
                    "context": {
                        "client": {
                            "clientName": "WEB_REMIX",
                            "clientVersion": "1.20250101.01.00",
                            "hl": "en",
                            "gl": "US"
                        }
                    },
                    "browseId": browse_id
                });
                let val = self
                    .post_innertube_json(
                        "https://music.youtube.com/youtubei/v1/browse?prettyPrint=false",
                        YTM_ORIGIN,
                        &body,
                    )
                    .await?;
                parse_ytm_browse_json(&val, ExternalPlatform::YouTubeMusic, browse_id, true)
                    .ok_or_else(|| "Could not parse YouTube Music album".to_string())
            }
            ExternalMusicLink::YouTubePlaylist {
                platform,
                list_id,
                fallback_video_id,
            } => {
                let clean_id = clean_yt_list_id(list_id);
                let browse_id = format!("VL{clean_id}");

                let ytm_body = serde_json::json!({
                    "context": {
                        "client": {
                            "clientName": "WEB_REMIX",
                            "clientVersion": "1.20250101.01.00",
                            "hl": "en",
                            "gl": "US"
                        }
                    },
                    "browseId": browse_id
                });
                let yt_body = serde_json::json!({
                    "context": {
                        "client": {
                            "clientName": "WEB",
                            "clientVersion": "2.20260301.00.00",
                            "hl": "en",
                            "gl": "US"
                        }
                    },
                    "browseId": browse_id
                });

                if *platform == ExternalPlatform::YouTube {
                    // Try `www.youtube.com` first for regular YouTube playlists so blocked YTM never stalls
                    if let Some(col) = self
                        .post_innertube_json(
                            "https://www.youtube.com/youtubei/v1/browse?prettyPrint=false",
                            "https://www.youtube.com",
                            &yt_body,
                        )
                        .await
                        .ok()
                        .and_then(|val| parse_yt_web_browse_json(&val, *platform, &clean_id))
                    {
                        return Ok(col);
                    }
                    if let Some(col) = self
                        .post_innertube_json(
                            "https://music.youtube.com/youtubei/v1/browse?prettyPrint=false",
                            YTM_ORIGIN,
                            &ytm_body,
                        )
                        .await
                        .ok()
                        .and_then(|val| parse_ytm_browse_json(&val, *platform, &clean_id, false))
                    {
                        return Ok(col);
                    }
                } else {
                    if let Some(col) = self
                        .post_innertube_json(
                            "https://music.youtube.com/youtubei/v1/browse?prettyPrint=false",
                            YTM_ORIGIN,
                            &ytm_body,
                        )
                        .await
                        .ok()
                        .and_then(|val| parse_ytm_browse_json(&val, *platform, &clean_id, false))
                    {
                        return Ok(col);
                    }
                    if let Some(col) = self
                        .post_innertube_json(
                            "https://www.youtube.com/youtubei/v1/browse?prettyPrint=false",
                            "https://www.youtube.com",
                            &yt_body,
                        )
                        .await
                        .ok()
                        .and_then(|val| parse_yt_web_browse_json(&val, *platform, &clean_id))
                    {
                        return Ok(col);
                    }
                }

                // 3. If URL was `watch?v={vid}&list={private_or_invalid}`, gracefully import the single video
                if let Some(vid) = fallback_video_id.as_deref() {
                    return self.fetch_youtube_single_track(*platform, vid).await;
                }

                Err("Could not load YouTube playlist (private or empty)".to_string())
            }
            ExternalMusicLink::Spotify { kind, id } => self.fetch_spotify_entity(*kind, id).await,
        }
    }

    /// Resolves a single `ExternalTrackMeta` to its best full-duration SoundCloud `Track`,
    /// checking the shared 320-entry canonical `LruCache` first.
    pub async fn match_external_track(&self, meta: &ExternalTrackMeta) -> Option<Track> {
        let clean_title = strip_video_noise_suffixes(&meta.title);
        let deriv_mask = requested_derivative_mask(&clean_title);
        if let Some(cached) = unified_track_cache_get(
            meta.source_id.as_deref(),
            &clean_title,
            &meta.artist,
            deriv_mask,
        ) {
            return Some(apply_external_metadata(cached, meta));
        }

        let artist_q = primary_artist_for_query(&meta.artist);
        let primary_query = if artist_q.is_empty() {
            clean_title.clone()
        } else {
            format!("{artist_q} {clean_title}")
        };

        let mut matched: Option<Track> = None;
        if let Ok((candidates, _)) = self.search_tracks(&primary_query, 12, 0).await {
            matched = pick_best_import_candidate(meta, candidates);
        }

        if matched.is_none() && !artist_q.is_empty() && !clean_title.is_empty() {
            matched = self
                .search_tracks(&clean_title, 10, 0)
                .await
                .ok()
                .and_then(|(fallback_cands, _)| pick_best_import_candidate(meta, fallback_cands));
        }

        if let Some(ref found) = matched {
            unified_track_cache_put(
                meta.source_id.as_deref(),
                &clean_title,
                &meta.artist,
                deriv_mask,
                found.clone(),
            );
        }
        matched
    }

    /// Extracts an external Spotify / YouTube link and matches its track(s) on SoundCloud
    /// (`MAX_IMPORT_CONCURRENCY = 4` via `global_resolve_semaphore()`, capped at `60` tracks).
    pub async fn resolve_external_music_link(
        &self,
        link: &ExternalMusicLink,
    ) -> Result<Resolved, String> {
        let entity = match link {
            ExternalMusicLink::Spotify { kind, id } => self.fetch_spotify_entity(*kind, id).await?,
            _ => self.fetch_youtube_entity(link).await?,
        };

        match entity {
            ExternalEntity::Track { platform, track } => {
                let clean_title = strip_video_noise_suffixes(&track.title);
                let deriv_mask = requested_derivative_mask(&clean_title);
                let resolved_track = if let Some(cached) = unified_track_cache_get(
                    track.source_id.as_deref(),
                    &clean_title,
                    &track.artist,
                    deriv_mask,
                ) {
                    apply_external_metadata(cached, &track)
                } else {
                    let _permit = global_resolve_semaphore()
                        .acquire()
                        .await
                        .map_err(|_| "Resolver semaphore closed".to_string())?;
                    self.match_external_track(&track).await.ok_or_else(|| {
                        format!(
                            "No playable stream found for {} track '{} - {}'",
                            platform.display_name(),
                            track.artist,
                            track.title
                        )
                    })?
                };
                Ok(Resolved::Track(Box::new(resolved_track)))
            }
            ExternalEntity::Collection {
                platform,
                source_key,
                title,
                creator,
                is_album,
                artwork_url,
                tracks,
            } => {
                let sem = global_resolve_semaphore();
                let futs = tracks
                    .into_iter()
                    .take(MAX_IMPORT_PLAYLIST_TRACKS)
                    .map(|meta| async move {
                        let clean_title = strip_video_noise_suffixes(&meta.title);
                        let deriv_mask = requested_derivative_mask(&clean_title);
                        if let Some(cached) = unified_track_cache_get(
                            meta.source_id.as_deref(),
                            &clean_title,
                            &meta.artist,
                            deriv_mask,
                        ) {
                            return Some(apply_external_metadata(cached, &meta));
                        }
                        let _permit = sem.acquire().await.ok()?;
                        self.match_external_track(&meta).await
                    });
                let results = join_all(futs).await;
                let mut seen_ids = HashSet::new();
                let matched_tracks: Vec<Track> = results
                    .into_iter()
                    .flatten()
                    .filter(|t| seen_ids.insert(t.id))
                    .collect();

                if matched_tracks.is_empty() {
                    return Err(format!("No playable streams matched for '{title}'"));
                }

                let final_art = artwork_url
                    .or_else(|| matched_tracks.first().and_then(|t| t.artwork_url.clone()));
                let count = matched_tracks.len();
                let creator_label = if creator.eq_ignore_ascii_case(platform.display_name()) {
                    platform.display_name().to_string()
                } else {
                    format!("{creator} · {}", platform.display_name())
                };

                Ok(Resolved::Playlist(Box::new(Playlist {
                    id: synthetic_imported_playlist_id(platform, &source_key),
                    title,
                    creator: creator_label,
                    creator_id: None,
                    is_album,
                    artwork_url: final_art,
                    track_count: count,
                    tracks: matched_tracks,
                })))
            }
        }
    }
}

// ── 4. Local Saved Imported Playlists (`imported_playlists.json`) ────────────

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct PersistedImportedPlaylists {
    version: u8,
    playlists: Vec<Playlist>,
}

/// Loads saved imported Spotify/YouTube playlists from `imported_playlists.json`.
pub fn load_imported_playlists(path: &Path) -> Vec<Playlist> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let parsed: PersistedImportedPlaylists = serde_json::from_slice(&bytes).unwrap_or_default();
    parsed
        .playlists
        .into_iter()
        .filter(|p| p.id != 0 && !p.tracks.is_empty())
        .take(MAX_SAVED_IMPORTED_PLAYLISTS)
        .map(|mut p| {
            p.track_count = p.tracks.len();
            p
        })
        .collect()
}

/// Serializes `playlists` to JSON and persists atomically off the UI thread via `motly-persist`.
pub fn save_imported_playlists_background(path: &Path, playlists: &[Playlist]) {
    if path.as_os_str().is_empty() {
        return;
    }
    let snapshot: Vec<Playlist> = playlists
        .iter()
        .take(MAX_SAVED_IMPORTED_PLAYLISTS)
        .cloned()
        .collect();
    let target = path.to_path_buf();
    crate::library::enqueue_write_deferred(target, move || {
        let payload = PersistedImportedPlaylists {
            version: 1,
            playlists: snapshot,
        };
        serde_json::to_vec(&payload).ok()
    });
}

/// Inserts or updates an imported playlist at the front of `list`. Returns `true` if newly added.
pub fn upsert_imported_playlist(list: &mut Vec<Playlist>, mut pl: Playlist) -> bool {
    pl.track_count = pl.tracks.len();
    let existed = if let Some(pos) = list.iter().position(|p| p.id == pl.id) {
        list.remove(pos);
        true
    } else {
        false
    };
    list.insert(0, pl);
    if list.len() > MAX_SAVED_IMPORTED_PLAYLISTS {
        list.truncate(MAX_SAVED_IMPORTED_PLAYLISTS);
    }
    !existed
}

/// Removes an imported playlist by `playlist_id`. Returns `true` if removed.
pub fn remove_imported_playlist(list: &mut Vec<Playlist>, playlist_id: u64) -> bool {
    if let Some(pos) = list.iter().position(|p| p.id == playlist_id) {
        list.remove(pos);
        true
    } else {
        false
    }
}

// ── 5. Bilingual UI Strings (`English` & `Tiếng Việt`) ───────────────────────

pub struct ImportStrings {
    pub home_import_tab: &'static str,
    pub import_url_hint: &'static str,
    pub import_btn: &'static str,
    pub paste_import_btn: &'static str,
    pub importing_btn: &'static str,
    pub save_imported_btn: &'static str,
    pub saved_imported_btn: &'static str,
    pub save_imported_tip: &'static str,
    pub unsave_imported_tip: &'static str,
    pub sync_to_sc_btn: &'static str,
    pub sync_to_sc_tip: &'static str,
    pub saved_empty_title: &'static str,
    pub saved_empty_sub: &'static str,
    pub saved_section_label: &'static str,
    pub toast_playlist_saved: &'static str,
    pub toast_playlist_removed: &'static str,
    pub toast_clipboard_not_link: &'static str,
}

static ENGLISH_IMPORT: ImportStrings = ImportStrings {
    home_import_tab: "Spotify & YouTube",
    import_url_hint: "Paste Spotify, YouTube or YouTube Music playlist / album / track link...",
    import_btn: "Import Link",
    paste_import_btn: "Paste & Import",
    importing_btn: "Importing...",
    save_imported_btn: "Save Imported Playlist",
    saved_imported_btn: "Saved ✓",
    save_imported_tip: "Save locally so you can re-open this playlist anytime (no account required)",
    unsave_imported_tip: "Click to remove from saved imported playlists",
    sync_to_sc_btn: "Add to Playlist…",
    sync_to_sc_tip: "Add all matched tracks into a SoundCloud playlist",
    saved_empty_title: "Import from Spotify & YouTube",
    saved_empty_sub: "Paste any Spotify, YouTube Music, or YouTube playlist, album, or song link above (or into the top Search bar) to play immediately.",
    saved_section_label: "Saved Imported Playlists",
    toast_playlist_saved: "Saved to Imported Playlists",
    toast_playlist_removed: "Removed from Imported Playlists",
    toast_clipboard_not_link: "Clipboard does not contain a Spotify, YouTube, or SoundCloud link",
};

static VIETNAMESE_IMPORT: ImportStrings = ImportStrings {
    home_import_tab: "Spotify & YouTube",
    import_url_hint: "Dán liên kết playlist / album / bài hát Spotify, YouTube hoặc YouTube Music...",
    import_btn: "Nhập liên kết",
    paste_import_btn: "Dán & Nhập nhanh",
    importing_btn: "Đang nhập...",
    save_imported_btn: "Lưu vào Playlists",
    saved_imported_btn: "Đã lưu ✓",
    save_imported_tip: "Lưu cục bộ để mở lại bất cứ lúc nào (không cần đăng nhập tài khoản)",
    unsave_imported_tip: "Bấm để bỏ lưu khỏi danh sách đã nhập",
    sync_to_sc_btn: "Thêm vào Playlist…",
    sync_to_sc_tip: "Thêm toàn bộ bài hát đã khớp vào Playlist SoundCloud",
    saved_empty_title: "Nhập nhạc từ Spotify & YouTube",
    saved_empty_sub: "Dán bất kỳ liên kết playlist, album hoặc bài hát Spotify, YouTube Music hay YouTube vào ô trên (hoặc ô Tìm kiếm) để phát ngay.",
    saved_section_label: "Playlist đã nhập & lưu",
    toast_playlist_saved: "Đã lưu vào Playlist đã nhập",
    toast_playlist_removed: "Đã xóa khỏi Playlist đã nhập",
    toast_clipboard_not_link: "Bộ nhớ tạm không chứa liên kết Spotify, YouTube hoặc SoundCloud",
};

static CHINESE_IMPORT: ImportStrings = ImportStrings {
    home_import_tab: "Spotify 和 YouTube",
    import_url_hint: "粘贴 Spotify、YouTube 或 YouTube Music 的播放列表、专辑或歌曲链接……",
    import_btn: "导入链接",
    paste_import_btn: "粘贴并导入",
    importing_btn: "正在导入……",
    save_imported_btn: "保存已导入的播放列表",
    saved_imported_btn: "已保存 ✓",
    save_imported_tip: "保存到本地，随时重新打开此播放列表（无需登录账号）",
    unsave_imported_tip: "点击可从已保存的导入列表中移除",
    sync_to_sc_btn: "添加到播放列表……",
    sync_to_sc_tip: "将所有匹配的歌曲添加到 SoundCloud 播放列表",
    saved_empty_title: "从 Spotify 和 YouTube 导入",
    saved_empty_sub: "将 Spotify、YouTube Music 或 YouTube 的播放列表、专辑或歌曲链接粘贴到上方（或顶部搜索栏），即可立即播放。",
    saved_section_label: "已保存的导入播放列表",
    toast_playlist_saved: "已保存到导入播放列表",
    toast_playlist_removed: "已从导入播放列表中移除",
    toast_clipboard_not_link: "剪贴板中不包含 Spotify、YouTube 或 SoundCloud 链接",
};

pub const fn imp_tr(lang: Language) -> &'static ImportStrings {
    match lang {
        Language::English => &ENGLISH_IMPORT,
        Language::Vietnamese => &VIETNAMESE_IMPORT,
        Language::Chinese => &CHINESE_IMPORT,
    }
}

pub fn importing_from_platform_toast(
    lang: Language,
    platform: ExternalPlatform,
    is_collection: bool,
) -> String {
    let name = platform.display_name();
    match (lang, is_collection) {
        (Language::English, true) => format!("Importing tracklist from {name}..."),
        (Language::English, false) => format!("Matching track from {name}..."),
        (Language::Vietnamese, true) => format!("Đang nhập danh sách nhạc từ {name}..."),
        (Language::Vietnamese, false) => format!("Đang tìm bản nhạc chuẩn từ {name}..."),
        (Language::Chinese, true) => format!("正在从 {name} 导入播放列表……"),
        (Language::Chinese, false) => format!("正在匹配来自 {name} 的歌曲……"),
    }
}

pub fn imported_playlist_ready_toast(lang: Language, title: &str, count: usize) -> String {
    match lang {
        Language::English => format!("Imported '{title}' ({count} playable tracks)"),
        Language::Vietnamese => format!("Đã nhập '{title}' ({count} bài hát phát ngay)"),
        Language::Chinese => format!("已导入“{title}”（{count} 首可播放歌曲）"),
    }
}

// ── Unit Tests ───────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_sc_track(id: u64, title: &str, artist: &str, duration_ms: u64, go_plus: bool) -> Track {
        Track {
            id,
            urn: format!("soundcloud:tracks:{id}"),
            title: title.to_string(),
            artist: artist.to_string(),
            artist_id: Some(100 + id),
            artist_urn: Some(format!("soundcloud:users:{}", 100 + id)),
            artist_avatar_url: None,
            duration_ms,
            artwork_url: Some(format!("https://i1.sndcdn.com/artworks-{id}-t200x200.jpg")),
            permalink_url: Some(format!("https://soundcloud.com/a/{id}")),
            track_authorization: Some(format!("auth_{id}")),
            is_go_plus: go_plus,
            liked: false,
        }
    }

    #[test]
    fn parse_external_music_url_handles_all_spotify_variants() {
        assert_eq!(
            parse_external_music_url("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=abcd1234"),
            Some(ExternalMusicLink::Spotify {
                kind: SpotifyKind::Playlist,
                id: "37i9dQZF1DXcBWIGoYBM5M".into(),
            })
        );
        assert_eq!(
            parse_external_music_url("  https://open.spotify.com/intl-vi/playlist/37i9dQZF1DX0XUsuxWHRQd?si=xyz#top "),
            Some(ExternalMusicLink::Spotify {
                kind: SpotifyKind::Playlist,
                id: "37i9dQZF1DX0XUsuxWHRQd".into(),
            })
        );
        assert_eq!(
            parse_external_music_url("https://open.spotify.com/embed/playlist/37i9dQZF1DX4JAvHpjipBk"),
            Some(ExternalMusicLink::Spotify {
                kind: SpotifyKind::Playlist,
                id: "37i9dQZF1DX4JAvHpjipBk".into(),
            })
        );
        assert_eq!(
            parse_external_music_url("open.spotify.com/album/4yP0hdKOZPNshxUOjY0cZj?si=1"),
            Some(ExternalMusicLink::Spotify {
                kind: SpotifyKind::Album,
                id: "4yP0hdKOZPNshxUOjY0cZj".into(),
            })
        );
        assert_eq!(
            parse_external_music_url("https://open.spotify.com/track/0VjIjW4GlUZAMYd2vXMi3b"),
            Some(ExternalMusicLink::Spotify {
                kind: SpotifyKind::Track,
                id: "0VjIjW4GlUZAMYd2vXMi3b".into(),
            })
        );
        assert_eq!(
            parse_external_music_url("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M"),
            Some(ExternalMusicLink::Spotify {
                kind: SpotifyKind::Playlist,
                id: "37i9dQZF1DXcBWIGoYBM5M".into(),
            })
        );
        assert_eq!(
            parse_external_music_url("spotify:album:4yP0hdKOZPNshxUOjY0cZj"),
            Some(ExternalMusicLink::Spotify {
                kind: SpotifyKind::Album,
                id: "4yP0hdKOZPNshxUOjY0cZj".into(),
            })
        );
        assert_eq!(
            parse_external_music_url("spotify:track:0VjIjW4GlUZAMYd2vXMi3b"),
            Some(ExternalMusicLink::Spotify {
                kind: SpotifyKind::Track,
                id: "0VjIjW4GlUZAMYd2vXMi3b".into(),
            })
        );
    }

    #[test]
    fn parse_external_music_url_handles_all_youtube_and_ytm_variants() {
        assert_eq!(
            parse_external_music_url("https://music.youtube.com/playlist?list=PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI"),
            Some(ExternalMusicLink::YouTubePlaylist {
                platform: ExternalPlatform::YouTubeMusic,
                list_id: "PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI".into(),
                fallback_video_id: None,
            })
        );
        assert_eq!(
            parse_external_music_url("https://www.youtube.com/playlist?list=VLPL4fGSI1pDJn6puJdseH2Rt9sMvt9E2M4i"),
            Some(ExternalMusicLink::YouTubePlaylist {
                platform: ExternalPlatform::YouTube,
                list_id: "PL4fGSI1pDJn6puJdseH2Rt9sMvt9E2M4i".into(),
                fallback_video_id: None,
            })
        );
        assert_eq!(
            parse_external_music_url("https://music.youtube.com/watch?v=4NRXx6U8ABQ&list=OLAK5uy_l4UqNJCpAF3kNaV37LHdRc_A07MmVdiSU"),
            Some(ExternalMusicLink::YouTubePlaylist {
                platform: ExternalPlatform::YouTubeMusic,
                list_id: "OLAK5uy_l4UqNJCpAF3kNaV37LHdRc_A07MmVdiSU".into(),
                fallback_video_id: Some("4NRXx6U8ABQ".into()),
            })
        );
        // Ephemeral auto-radio `list=RDAMVM...` on a watch URL resolves the song directly
        assert_eq!(
            parse_external_music_url("https://music.youtube.com/watch?v=4NRXx6U8ABQ&list=RDAMVM4NRXx6U8ABQ"),
            Some(ExternalMusicLink::YouTubeTrack {
                platform: ExternalPlatform::YouTubeMusic,
                video_id: "4NRXx6U8ABQ".into(),
            })
        );
        assert_eq!(
            parse_external_music_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            Some(ExternalMusicLink::YouTubeTrack {
                platform: ExternalPlatform::YouTube,
                video_id: "dQw4w9WgXcQ".into(),
            })
        );
        assert_eq!(
            parse_external_music_url("https://youtu.be/dQw4w9WgXcQ?si=share123"),
            Some(ExternalMusicLink::YouTubeTrack {
                platform: ExternalPlatform::YouTube,
                video_id: "dQw4w9WgXcQ".into(),
            })
        );
        assert_eq!(
            parse_external_music_url("https://music.youtube.com/browse/MPREb_TH6Wut5eTMQ"),
            Some(ExternalMusicLink::YouTubeAlbum {
                browse_id: "MPREb_TH6Wut5eTMQ".into(),
            })
        );
        assert_eq!(
            parse_external_music_url("https://music.youtube.com/browse/VLPLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI"),
            Some(ExternalMusicLink::YouTubePlaylist {
                platform: ExternalPlatform::YouTubeMusic,
                list_id: "PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI".into(),
                fallback_video_id: None,
            })
        );

        // Rejects plain queries & SoundCloud links
        assert!(!is_external_music_url("son tung mtp chung ta cua tuong lai"));
        assert!(!is_external_music_url("https://soundcloud.com/artist/track"));
        assert!(!is_external_music_url("https://open.spotify.com/search/lofi"));
    }

    #[test]
    fn spotify_next_data_extraction_and_embed_json_parsing_work_for_playlists_and_tracks() {
        let html = r#"<!DOCTYPE html><html><head></head><body>
            <div id="main"></div>
            <script type="application/json" id="__NEXT_DATA__">{
                "props": {
                    "pageProps": {
                        "state": {
                            "data": {
                                "entity": {
                                    "type": "playlist",
                                    "name": "V-Pop Không Thể Thiếu",
                                    "title": "V-Pop Không Thể Thiếu",
                                    "subtitle": "Spotify",
                                    "visualIdentity": {
                                        "image": [
                                            {"url": "https://image-cdn-ak.spotifycdn.com/image/small64", "maxWidth": 64, "maxHeight": 64},
                                            {"url": "https://image-cdn-ak.spotifycdn.com/image/hd300", "maxWidth": 300, "maxHeight": 300}
                                        ]
                                    },
                                    "trackList": [
                                        {
                                            "uri": "spotify:track:t1",
                                            "title": "Chúng Ta Của Tương Lai",
                                            "subtitle": "Sơn Tùng M-TP",
                                            "duration": 249000,
                                            "entityType": "track"
                                        },
                                        {
                                            "uri": "spotify:track:t2",
                                            "title": "Bình Yên",
                                            "subtitle": "Vũ.,\u00a0Binz",
                                            "duration": 212500,
                                            "entityType": "track"
                                        }
                                    ]
                                }
                            }
                        }
                    }
                }
            }</script></body></html>"#;

        let slice = extract_spotify_next_data_json(html).expect("must slice __NEXT_DATA__");
        let parsed =
            parse_spotify_embed_json(slice, SpotifyKind::Playlist, "37i9dQZF1DX4g8Gs5nUhpp")
                .expect("must parse playlist");

        match parsed {
            ExternalEntity::Collection {
                platform,
                title,
                creator,
                is_album,
                artwork_url,
                tracks,
                ..
            } => {
                assert_eq!(platform, ExternalPlatform::Spotify);
                assert_eq!(title, "V-Pop Không Thể Thiếu");
                assert_eq!(creator, "Spotify");
                assert!(!is_album);
                assert_eq!(
                    artwork_url.as_deref(),
                    Some("https://image-cdn-ak.spotifycdn.com/image/hd300")
                );
                assert_eq!(tracks.len(), 2);
                assert_eq!(tracks[0].title, "Chúng Ta Của Tương Lai");
                assert_eq!(tracks[0].artist, "Sơn Tùng M-TP");
                assert_eq!(tracks[0].duration_ms, Some(249_000));
                // Non-breaking space `\u00a0` normalized to ASCII space
                assert_eq!(tracks[1].artist, "Vũ., Binz");
            }
            other => panic!("expected collection, got {other:?}"),
        }

        // Single track with `artists` array + `subtitle: null`
        let track_json = r#"{
            "props": { "pageProps": { "state": { "data": { "entity": {
                "type": "track",
                "title": "Blinding Lights",
                "artists": [{"name": "The Weeknd"}],
                "duration": 200040,
                "coverArt": { "sources": [{"url": "https://i.scdn.co/image/cover1"}] }
            }}}}}}"#;
        match parse_spotify_embed_json(track_json, SpotifyKind::Track, "0VjIjW4GlUZAMYd2vXMi3b")
            .expect("single track")
        {
            ExternalEntity::Track { track, .. } => {
                assert_eq!(track.title, "Blinding Lights");
                assert_eq!(track.artist, "The Weeknd");
                assert_eq!(track.duration_ms, Some(200_040));
                assert_eq!(
                    track.artwork_url.as_deref(),
                    Some("https://i.scdn.co/image/cover1")
                );
            }
            other => panic!("expected single track, got {other:?}"),
        }

        // HTML `<meta>` + `<title>` fallback
        let fallback_html = r#"<html><head>
            <title>Don&#x27;t Start Now - song and lyrics by Dua Lipa | Spotify</title>
            <meta name="music:duration" content="183" />
        </head></html>"#;
        let fb = parse_spotify_html_meta_fallback(
            fallback_html,
            None,
            Some("https://i.scdn.co/image/dua"),
        )
        .expect("fallback meta");
        assert_eq!(fb.title, "Don't Start Now");
        assert_eq!(fb.artist, "Dua Lipa");
        assert_eq!(fb.duration_ms, Some(183_000));
    }

    #[test]
    fn innertube_ytm_and_yt_web_playlist_json_parsers_extract_clean_tracks() {
        let ytm_json = serde_json::json!({
            "contents": {
                "twoColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicResponsiveHeaderRenderer": {
                                            "title": { "runs": [{"text": "After Hours"}] },
                                            "straplineTextOne": { "runs": [{"text": "The Weeknd"}] },
                                            "subtitle": { "runs": [{"text": "Album"}, {"text": " • "}, {"text": "2020"}] },
                                            "thumbnail": {
                                                "musicThumbnailRenderer": {
                                                    "thumbnail": {
                                                        "thumbnails": [{"url": "https://lh3.googleusercontent.com/album500", "width": 500, "height": 500}]
                                                    }
                                                }
                                            }
                                        }
                                    }]
                                }
                            }
                        }
                    }],
                    "secondaryContents": {
                        "sectionListRenderer": {
                            "contents": [{
                                "musicShelfRenderer": {
                                    "contents": [
                                        {
                                            "musicResponsiveListItemRenderer": {
                                                "playlistItemData": { "videoId": "JH398xAYpZA" },
                                                "flexColumns": [
                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{"text": "Alone Again"}] } } },
                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": {} } },
                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{"text": "55M plays"}] } } }
                                                ],
                                                "fixedColumns": [
                                                    { "musicResponsiveListItemFixedColumnRenderer": { "text": { "runs": [{"text": "4:10"}] } } }
                                                ]
                                            }
                                        }
                                    ]
                                }
                            }]
                        }
                    }
                }
            }
        });

        let parsed = parse_ytm_browse_json(
            &ytm_json,
            ExternalPlatform::YouTubeMusic,
            "MPREb_TH6Wut5eTMQ",
            true,
        )
        .expect("ytm album");

        match parsed {
            ExternalEntity::Collection {
                title,
                creator,
                is_album,
                tracks,
                ..
            } => {
                assert_eq!(title, "After Hours");
                assert_eq!(creator, "The Weeknd");
                assert!(is_album);
                assert_eq!(tracks.len(), 1);
                assert_eq!(tracks[0].title, "Alone Again");
                // Must inherit album artist ("The Weeknd") and NEVER "55M plays"!
                assert_eq!(tracks[0].artist, "The Weeknd");
                assert_eq!(tracks[0].duration_ms, Some(250_000));
            }
            other => panic!("expected collection, got {other:?}"),
        }

        // Standard YouTube WEB fallback (`playlistVideoRenderer`)
        let yt_web_json = serde_json::json!({
            "metadata": { "playlistMetadataRenderer": { "title": "Chill Mix" } },
            "header": { "playlistHeaderRenderer": { "ownerText": { "runs": [{"text": "Lofi Girl"}] } } },
            "contents": {
                "playlistVideoListRenderer": {
                    "contents": [{
                        "playlistVideoRenderer": {
                            "videoId": "abc12345678",
                            "title": { "runs": [{"text": "Nujabes - Feather (Official Audio)"}] },
                            "shortBylineText": { "runs": [{"text": "Nujabes - Topic"}] },
                            "lengthSeconds": "175"
                        }
                    }]
                }
            }
        });

        match parse_yt_web_browse_json(&yt_web_json, ExternalPlatform::YouTube, "PL12345")
            .expect("yt web playlist")
        {
            ExternalEntity::Collection {
                title,
                creator,
                tracks,
                ..
            } => {
                assert_eq!(title, "Chill Mix");
                assert_eq!(creator, "Lofi Girl");
                assert_eq!(tracks.len(), 1);
                assert_eq!(tracks[0].title, "Feather");
                assert_eq!(tracks[0].artist, "Nujabes");
                assert_eq!(tracks[0].duration_ms, Some(175_000));
            }
            other => panic!("expected collection, got {other:?}"),
        }
    }

    #[test]
    fn anti_cover_candidate_scorer_prefers_official_full_stream_over_covers_karaoke_and_previews() {
        let meta = ExternalTrackMeta {
            title: "Chúng Ta Của Tương Lai".to_string(),
            artist: "Sơn Tùng M-TP".to_string(),
            duration_ms: Some(249_000),
            artwork_url: Some("https://i.scdn.co/image/official_cover".to_string()),
            source_id: None,
        };

        let karaoke = sample_sc_track(
            1,
            "Chúng Ta Của Tương Lai (Karaoke Nhạc Sống Beat Chuẩn)",
            "Beat Việt",
            249_000,
            false,
        );
        let cover = sample_sc_track(
            2,
            "Chúng Ta Của Tương Lai - Guitar Cover",
            "Acoustic Boy",
            248_000,
            false,
        );
        let go_plus_snip = sample_sc_track(
            3,
            "Chúng Ta Của Tương Lai",
            "Sơn Tùng M-TP",
            30_000,
            true,
        );
        let sped_up = sample_sc_track(
            4,
            "Chung Ta Cua Tuong Lai (Sped Up + Reverb)",
            "TikTok Edits",
            195_000,
            false,
        );
        let official = sample_sc_track(
            5,
            "Chung Ta Cua Tuong Lai",
            "Son Tung M-TP Official",
            248_500,
            false,
        );

        let sc_official = score_import_candidate(&meta, &official);
        let sc_karaoke = score_import_candidate(&meta, &karaoke);
        let sc_cover = score_import_candidate(&meta, &cover);
        let sc_snip = score_import_candidate(&meta, &go_plus_snip);
        let sc_sped = score_import_candidate(&meta, &sped_up);

        assert!(sc_official > 80.0, "official score={sc_official}");
        assert!(sc_official > sc_karaoke + 50.0);
        assert!(sc_official > sc_cover + 50.0);
        assert!(sc_official > sc_snip + 80.0);
        assert!(sc_official > sc_sped + 40.0);

        let picked = pick_best_import_candidate(
            &meta,
            vec![karaoke, cover, go_plus_snip, sped_up, official],
        )
        .expect("must pick official");
        assert_eq!(picked.id, 5);
        // Clean Spotify/YouTube metadata & artwork preserved!
        assert_eq!(picked.title, "Chúng Ta Của Tương Lai");
        assert_eq!(picked.artist, "Sơn Tùng M-TP");
        assert_eq!(
            picked.artwork_url.as_deref(),
            Some("https://i.scdn.co/image/official_cover")
        );
    }

    #[test]
    fn synthetic_imported_playlist_ids_roundtrip_platform_and_persist_cleanly() {
        let sp_id = synthetic_imported_playlist_id(ExternalPlatform::Spotify, "spotify:playlist:abc");
        let ytm_id = synthetic_imported_playlist_id(ExternalPlatform::YouTubeMusic, "yt:PL123");
        let yt_id = synthetic_imported_playlist_id(ExternalPlatform::YouTube, "yt:PL456");

        assert!(is_imported_playlist_id(sp_id));
        assert_eq!(imported_playlist_platform(sp_id), Some(ExternalPlatform::Spotify));
        assert_eq!(imported_playlist_platform(ytm_id), Some(ExternalPlatform::YouTubeMusic));
        assert_eq!(imported_playlist_platform(yt_id), Some(ExternalPlatform::YouTube));
        assert!(!is_imported_playlist_id(123_456_789));

        let mut list = Vec::new();
        let pl = Playlist {
            id: sp_id,
            title: "My Spotify Mix".into(),
            creator: "Spotify".into(),
            creator_id: None,
            is_album: false,
            artwork_url: None,
            track_count: 1,
            tracks: vec![sample_sc_track(9, "Song", "Artist", 200_000, false)],
        };
        assert!(upsert_imported_playlist(&mut list, pl.clone()));
        assert!(!upsert_imported_playlist(&mut list, pl));
        assert_eq!(list.len(), 1);
        assert!(remove_imported_playlist(&mut list, sp_id));
        assert!(list.is_empty());
    }

    #[test]
    fn bilingual_import_strings_are_complete_and_distinct() {
        let en = imp_tr(Language::English);
        let vi = imp_tr(Language::Vietnamese);
        assert_ne!(en.save_imported_btn, vi.save_imported_btn);
        assert_ne!(en.saved_empty_title, vi.saved_empty_title);
        assert!(
            importing_from_platform_toast(Language::Vietnamese, ExternalPlatform::Spotify, true)
                .contains("Spotify")
        );
    }

    #[test]
    fn youtube_2026_lockup_viewmodel_and_ytm_next_single_track_parse_cleanly() {
        let lvm_json = serde_json::json!({
            "header": {
                "pageHeaderRenderer": {
                    "pageTitle": "Top 100 Global",
                    "content": {
                        "pageHeaderViewModel": {
                            "metadata": {
                                "contentMetadataViewModel": {
                                    "metadataRows": [{
                                        "metadataParts": [{
                                            "avatarStack": {
                                                "avatarStackViewModel": {
                                                    "text": { "content": "by YouTube Charts" }
                                                }
                                            }
                                        }]
                                    }]
                                }
                            }
                        }
                    }
                }
            },
            "contents": {
                "itemSectionRenderer": {
                    "contents": [{
                        "lockupViewModel": {
                            "contentId": "Ddm7VUgw5Vw",
                            "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
                            "contentImage": {
                                "thumbnailViewModel": {
                                    "image": {
                                        "sources": [{"url": "https://i.ytimg.com/vi/Ddm7VUgw5Vw/hqdefault.jpg", "width": 336}]
                                    },
                                    "overlays": [{
                                        "thumbnailBottomOverlayViewModel": {
                                            "badges": [{
                                                "thumbnailBadgeViewModel": { "text": "2:58" }
                                            }]
                                        }
                                    }]
                                }
                            },
                            "metadata": {
                                "lockupMetadataViewModel": {
                                    "title": { "content": "\u{200e}\u{2068}Blinding Lights (Official Video)\u{2069}" },
                                    "metadata": {
                                        "contentMetadataViewModel": {
                                            "metadataRows": [{
                                                "metadataParts": [{
                                                    "text": { "content": "The Weeknd - Topic" }
                                                }]
                                            }]
                                        }
                                    }
                                }
                            }
                        }
                    }]
                }
            }
        });

        match parse_yt_web_browse_json(&lvm_json, ExternalPlatform::YouTube, "PLCharts")
            .expect("lockupViewModel playlist")
        {
            ExternalEntity::Collection {
                title,
                creator,
                tracks,
                ..
            } => {
                assert_eq!(title, "Top 100 Global");
                assert_eq!(creator, "YouTube Charts");
                assert_eq!(tracks.len(), 1);
                assert_eq!(tracks[0].title, "Blinding Lights");
                assert_eq!(tracks[0].artist, "The Weeknd");
                assert_eq!(tracks[0].duration_ms, Some(178_000));
            }
            other => panic!("expected collection, got {other:?}"),
        }

        let next_json = serde_json::json!({
            "contents": {
                "playlistPanelVideoRenderer": {
                    "videoId": "4NRXx6U8ABQ",
                    "selected": true,
                    "title": { "runs": [{"text": "Blinding Lights (Official Music Video)"}] },
                    "longBylineText": { "runs": [{"text": "The Weeknd"}, {"text": " • "}, {"text": "1B views"}] },
                    "lengthText": { "runs": [{"text": "3:20"}] }
                }
            }
        });
        let single = parse_ytm_next_track_json(&next_json, "4NRXx6U8ABQ").expect("ytm next track");
        assert_eq!(single.title, "Blinding Lights");
        assert_eq!(single.artist, "The Weeknd");
        assert_eq!(single.duration_ms, Some(200_000));
    }

    #[test]
    fn imported_playlists_disk_persistence_roundtrips_via_background_worker() {
        let dir = std::env::temp_dir().join(format!(
            "motly_ext_imp_test_{}",
            std::process::id()
        ));
        let path = dir.join("imported_playlists.json");
        let sp_id = synthetic_imported_playlist_id(ExternalPlatform::Spotify, "spotify:album:xyz");
        let pl = Playlist {
            id: sp_id,
            title: "After Hours".into(),
            creator: "The Weeknd · Spotify".into(),
            creator_id: None,
            is_album: true,
            artwork_url: Some("https://i.scdn.co/image/ah".into()),
            track_count: 1,
            tracks: vec![sample_sc_track(42, "Alone Again", "The Weeknd", 250_000, false)],
        };

        save_imported_playlists_background(&path, &[pl]);
        crate::library::flush_pending_writes();

        let loaded = load_imported_playlists(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, sp_id);
        assert_eq!(loaded[0].title, "After Hours");
        assert!(loaded[0].is_album);
        assert_eq!(loaded[0].tracks.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn kelvin_k_and_multibyte_utf8_suffix_stripping_never_panics() {
        // U+212A KELVIN SIGN ('K') is 3 bytes in UTF-8 whose `.to_lowercase()` is 1-byte 'k',
        // and U+0130 ('İ') / U+023A ('Ⱥ') change UTF-8 byte length across case mappings.
        let kelvin_input = "Tình Yêu [4\u{212A}]";
        let stripped_kelvin = strip_video_noise_suffixes(kelvin_input);
        assert_eq!(stripped_kelvin, "Tình Yêu");

        let kelvin_with_mv = "Tình Yêu [4\u{212A}] (Official Music Video)";
        assert_eq!(strip_video_noise_suffixes(kelvin_with_mv), "Tình Yêu");

        // Multi-byte characters preserved in NFC whose lowercase byte-length differs must NEVER panic!
        let dotted_i = "Tình Yêu [\u{0130}4k]";
        assert_eq!(strip_video_noise_suffixes(dotted_i), "Tình Yêu [\u{0130}4k]");

        let stroke_a = "Tình Yêu [\u{023A}4k] (Official Video)";
        assert_eq!(strip_video_noise_suffixes(stroke_a), "Tình Yêu [\u{023A}4k]");
    }

    #[test]
    fn spotify_embed_caps_track_list_at_60_prefers_300px_cover_and_decouples_badge_rgb() {
        assert_eq!(ExternalPlatform::Spotify.badge_rgb(), [29, 185, 84]);
        assert_eq!(ExternalPlatform::YouTubeMusic.badge_rgb(), [255, 78, 69]);
        assert_eq!(ExternalPlatform::YouTube.badge_rgb(), [255, 78, 69]);

        let mut items = Vec::with_capacity(95);
        for i in 0..95 {
            items.push(serde_json::json!({
                "uri": format!("spotify:track:trk{i}"),
                "title": format!("Song {i}"),
                "subtitle": "Artist",
                "duration": 180_000,
                "entityType": "track"
            }));
        }
        let payload = serde_json::json!({
            "props": {
                "pageProps": {
                    "state": {
                        "data": {
                            "entity": {
                                "title": "Mega Playlist",
                                "subtitle": "Spotify",
                                "coverArt": {
                                    "sources": [
                                        {"url": "https://i.scdn.co/image/small64", "width": 64, "height": 64},
                                        {"url": "https://i.scdn.co/image/mid300", "width": 300, "height": 300},
                                        {"url": "https://i.scdn.co/image/large640", "width": 640, "height": 640}
                                    ]
                                },
                                "trackList": items
                            }
                        }
                    }
                }
            }
        });
        let parsed = parse_spotify_embed_json(
            &payload.to_string(),
            SpotifyKind::Playlist,
            "mega123",
        )
        .expect("capped playlist");
        match parsed {
            ExternalEntity::Collection {
                artwork_url,
                tracks,
                ..
            } => {
                assert_eq!(tracks.len(), MAX_IMPORT_PLAYLIST_TRACKS);
                assert_eq!(
                    artwork_url.as_deref(),
                    Some("https://i.scdn.co/image/mid300"),
                    "must prefer 300x300 over 640x640 to avoid 1.6 MB RGBA decode"
                );
            }
            other => panic!("expected collection, got {other:?}"),
        }
    }
}
