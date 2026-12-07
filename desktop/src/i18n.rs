//! Trilingual application localization (`简体中文` default, `English`, and `Tiếng Việt`).
//!
//! Uses `&'static Strings` lookup tables so UI rendering pays zero heap allocations
//! per frame for static strings while keeping formatting helpers self-contained.

use serde::{Deserialize, Serialize};

/// Supported UI display languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    English,
    Vietnamese,
    #[default]
    Chinese,
}

impl Language {
    pub const ALL: [Self; 3] = [Self::Chinese, Self::English, Self::Vietnamese];

    pub const fn native_name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Vietnamese => "Tiếng Việt",
            Self::Chinese => "简体中文",
        }
    }
}

pub struct Strings {
    // Sidebar & Navigation
    pub nav_search: &'static str,
    pub nav_likes: &'static str,
    pub nav_playlists: &'static str,
    pub nav_queue: &'static str,
    pub nav_settings: &'static str,
    pub sidebar_playlists_header: &'static str,
    pub sidebar_expand: &'static str,
    pub sidebar_collapse: &'static str,

    // Top bar & Search
    pub search_placeholder: &'static str,
    pub search_clear: &'static str,
    pub account_signin_tip: &'static str,
    pub account_settings_suffix: &'static str,
    pub search_tab_tracks: &'static str,
    pub search_tab_users: &'static str,
    pub search_users_empty_title: &'static str,
    pub search_users_empty_sub: &'static str,
    pub search_empty_title: &'static str,
    pub search_empty_sub: &'static str,
    pub search_results_label: &'static str,
    pub search_users_label: &'static str,
    pub play_all: &'static str,
    pub load_more: &'static str,
    pub loading: &'static str,

    // Likes, Playlists, Queue & Widgets
    pub likes_signin_title: &'static str,
    pub likes_signin_sub: &'static str,
    pub playlists_signin_title: &'static str,
    pub playlists_signin_sub: &'static str,
    pub signin_with_soundcloud: &'static str,
    pub account_settings_btn: &'static str,
    pub likes_title: &'static str,
    pub likes_refresh_tip: &'static str,
    pub likes_filter_hint: &'static str,
    pub likes_empty_match_title: &'static str,
    pub likes_empty_match_sub: &'static str,
    pub load_more_likes: &'static str,
    pub playlists_title: &'static str,
    pub playlists_refresh_tip: &'static str,
    pub playlists_empty_title: &'static str,
    pub playlists_empty_sub: &'static str,
    pub playlist_badge: &'static str,
    pub album_badge: &'static str,
    pub play_playlist_tip: &'static str,
    pub play_btn: &'static str,
    pub shuffle_btn: &'static str,
    pub clear_btn: &'static str,
    pub queue_title: &'static str,
    pub queue_empty_title: &'static str,
    pub queue_empty_sub: &'static str,
    pub like_tip: &'static str,
    pub unlike_tip: &'static str,
    pub add_to_queue_tip: &'static str,
    pub remove_from_queue_tip: &'static str,

    // Artist Profile View
    pub artist_fallback_name: &'static str,
    pub artist_profile_header: &'static str,
    pub back_tip: &'static str,
    pub refresh_profile_tip: &'static str,
    pub open_in_browser_tip: &'static str,
    pub retry_btn: &'static str,
    pub loading_profile: &'static str,
    pub creator_badge: &'static str,
    pub verified_badge: &'static str,
    pub play_popular_btn: &'static str,
    pub updating_btn: &'static str,
    pub following_btn: &'static str,
    pub follow_btn: &'static str,
    pub prof_popular_label: &'static str,
    pub prof_tracks_label: &'static str,
    pub prof_playlists_label: &'static str,
    pub prof_likes_label: &'static str,
    pub prof_no_tracks_title: &'static str,
    pub prof_no_tracks_sub: &'static str,
    pub prof_no_uploads_title: &'static str,
    pub prof_no_uploads_sub: &'static str,
    pub prof_no_playlists_title: &'static str,
    pub prof_no_playlists_sub: &'static str,
    pub prof_no_likes_title: &'static str,
    pub prof_no_likes_sub: &'static str,

    // Now Playing & Player Bar
    pub now_playing_upper: &'static str,
    pub now_playing_tip: &'static str,
    pub close_now_playing_tip: &'static str,
    pub close_now_playing_esc_tip: &'static str,
    pub nothing_playing: &'static str,
    pub up_next: &'static str,
    pub clear_queue_tip: &'static str,
    pub shuffle_upcoming_tip: &'static str,
    pub like_track_tip: &'static str,
    pub unlike_track_tip: &'static str,
    pub copy_sc_link_tip: &'static str,
    pub ready_to_play: &'static str,
    pub play_space_tip: &'static str,
    pub pause_space_tip: &'static str,
    pub prev_tip: &'static str,
    pub next_tip: &'static str,
    pub shuffle_tip: &'static str,
    pub mute_tip: &'static str,
    pub unmute_tip: &'static str,
    pub audio_eq_speed_tip: &'static str,

    // Window Controls & Tray
    pub win_minimize: &'static str,
    pub win_maximize: &'static str,
    pub win_restore: &'static str,
    pub win_close: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_hide: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_show: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_play_pause: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_play: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_pause: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_next: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_prev: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_quit: &'static str,

    // Settings
    pub settings_title: &'static str,
    pub tab_audio: &'static str,
    pub tab_equalizer: &'static str,
    pub tab_appearance: &'static str,
    pub tab_storage: &'static str,
    pub tab_account: &'static str,
    pub tab_about: &'static str,
    pub audio_device_title: &'static str,
    pub audio_device_sub: &'static str,
    pub system_default: &'static str,
    pub rescan_devices_tip: &'static str,
    pub default_endpoint_note: &'static str,
    pub stream_quality_title: &'static str,
    pub stream_quality_sub: &'static str,
    pub prefer_hq_title: &'static str,
    pub prefer_hq_sub: &'static str,
    pub preview_badge_tip: &'static str,
    pub preview_now_playing_note: &'static str,
    pub preview_toast: &'static str,
    pub eq_title: &'static str,
    pub eq_sub: &'static str,
    pub eq_enable: &'static str,
    pub eq_anti_clip: &'static str,
    pub lang_card_title: &'static str,
    pub lang_card_sub: &'static str,
    pub backdrop_title: &'static str,
    pub backdrop_sub: &'static str,
    pub accent_title: &'static str,
    pub accent_sub: &'static str,
    pub density_title: &'static str,
    pub density_sub: &'static str,
    pub compact_rows_title: &'static str,
    pub compact_rows_sub: &'static str,
    pub frameless_title: &'static str,
    pub frameless_sub: &'static str,
    pub cache_title: &'static str,
    pub cache_sub: &'static str,
    pub clear_cache_btn: &'static str,
    pub cache_limit_title: &'static str,
    pub tray_card_title: &'static str,
    pub tray_card_sub: &'static str,
    pub close_to_tray_title: &'static str,
    pub close_to_tray_sub: &'static str,
    pub about_desc: &'static str,
    pub about_engine: &'static str,
    pub about_config_prefix: &'static str,
    pub about_cache_prefix: &'static str,
    pub about_crash_prefix: &'static str,
    pub about_license: &'static str,

    // Login & Account View
    pub account_card_title: &'static str,
    pub account_card_sub: &'static str,
    pub browser_tab_chromium: &'static str,
    pub browser_tab_firefox: &'static str,
    pub browser_tab_manual: &'static str,
    pub recommended_badge: &'static str,
    pub chromium_heading: &'static str,
    pub chromium_desc: &'static str,
    pub signin_browser_allow_btn: &'static str,
    pub connecting_btn: &'static str,
    pub use_backup_server_btn: &'static str,
    pub gateway_hint: &'static str,
    pub waiting_browser_allow: &'static str,
    pub server_motly_badge: &'static str,
    pub server_backup_badge: &'static str,
    pub open_link_btn: &'static str,
    pub copy_link_btn: &'static str,
    pub cancel_btn: &'static str,
    pub firefox_heading: &'static str,
    pub firefox_step1: &'static str,
    pub firefox_step2: &'static str,
    pub import_firefox_btn: &'static str,
    pub firefox_fallback_oauth_btn: &'static str,
    pub manual_heading: &'static str,
    pub manual_step1: &'static str,
    pub manual_step2: &'static str,
    pub manual_step3: &'static str,
    pub show_token_btn: &'static str,
    pub hide_token_btn: &'static str,
    pub clear_input_btn: &'static str,
    pub verifying_btn: &'static str,
    pub signin_btn: &'static str,
    pub view_profile_btn: &'static str,
    pub sync_library_btn: &'static str,
    pub sign_out_btn: &'static str,
    pub standard_account: &'static str,
    pub mode_direct_api: &'static str,
    pub mode_motly_oauth: &'static str,
    pub mode_backup_oauth: &'static str,
    pub mode_signed_in: &'static str,

    // Toasts & Errors
    pub toast_opening_browser: &'static str,
    pub toast_opening_backup_browser: &'static str,
    pub toast_oauth_cancelled: &'static str,
    pub toast_cookie_imported: &'static str,
    pub toast_cookie_not_found: &'static str,
    pub err_invalid_token: &'static str,
    pub toast_signed_out: &'static str,
    pub toast_signin_to_follow: &'static str,
    pub toast_signin_to_like: &'static str,
    pub toast_queue_shuffled: &'static str,
    pub toast_link_copied: &'static str,
    pub toast_track_link_copied: &'static str,
    pub toast_syncing_library: &'static str,

    // [audio] DSP, Custom EQ, Sleep Timer & Synced Lyrics
    pub lyrics_tab: &'static str,
    pub lyrics_loading: &'static str,
    pub lyrics_empty_title: &'static str,
    pub lyrics_empty_sub: &'static str,
    pub lyrics_instrumental: &'static str,
    pub lyrics_synced_badge: &'static str,
    pub lyrics_plain_badge: &'static str,
    pub lyrics_seek_tip: &'static str,
    pub sleep_timer_title: &'static str,
    pub sleep_timer_sub: &'static str,
    pub sleep_end_of_track: &'static str,
    pub sleep_cancel: &'static str,
    pub sleep_eot_short: &'static str,
    pub keep_pitch_title: &'static str,
    pub keep_pitch_sub: &'static str,
    pub speed_normal_chip: &'static str,
    pub speed_nightcore_chip: &'static str,
    pub speed_slowed_chip: &'static str,
    pub dsp_transitions_title: &'static str,
    pub dsp_transitions_sub: &'static str,
    pub normalize_vol_title: &'static str,
    pub normalize_vol_sub: &'static str,
    pub gapless_title: &'static str,
    pub gapless_sub: &'static str,
    pub eq_custom_placeholder: &'static str,
    pub eq_save_preset_btn: &'static str,
    pub eq_rename_btn: &'static str,
    pub eq_delete_btn: &'static str,
    pub eq_save_rename_btn: &'static str,
    // [smart-crossfade]
    pub smart_crossfade_title: &'static str,
    pub smart_crossfade_sub: &'static str,
    pub xf_chip_off: &'static str,
    pub xf_chip_auto_smart: &'static str,
    // [opt-07]
    pub low_spec_title: &'static str,
    pub low_spec_sub: &'static str,
    // [ytm-search]
    pub search_placeholder_links: &'static str,
    pub search_source_ytm: &'static str,
    pub search_source_sc: &'static str,
    pub search_source_ytm_tip: &'static str,
    pub search_source_sc_tip: &'static str,
    pub search_empty_title_ytm: &'static str,
    pub search_empty_sub_ytm: &'static str,
    // [native-adblock]
    pub adblock_card_title: &'static str,
    pub adblock_card_sub: &'static str,
    pub adblock_toggle_title: &'static str,
    pub adblock_toggle_sub: &'static str,
    pub hide_previews_title: &'static str,
    pub hide_previews_sub: &'static str,
}

static ENGLISH_STRINGS: Strings = Strings {
    nav_search: "Search",
    nav_likes: "Liked Tracks",
    nav_playlists: "Playlists",
    nav_queue: "Queue",
    nav_settings: "Settings",
    sidebar_playlists_header: "PLAYLISTS",
    sidebar_expand: "Expand sidebar",
    sidebar_collapse: "Collapse sidebar",

    search_placeholder: "Search tracks, artists, remixes...",
    search_clear: "Clear search",
    account_signin_tip: "Sign in to SoundCloud",
    account_settings_suffix: "Account Settings",
    search_tab_tracks: "Tracks",
    search_tab_users: "Artists & Users",
    search_users_empty_title: "Find Artists & Creators",
    search_users_empty_sub: "Search by artist handle or display name, then click a profile card to explore their tracks.",
    search_empty_title: "Search SoundCloud",
    search_empty_sub: "Press Enter or Ctrl+F to find tracks, artists, and DJ sets.",
    search_results_label: "Search Results",
    search_users_label: "Artists & Users",
    play_all: "Play All",
    load_more: "Load More",
    loading: "Loading...",

    likes_signin_title: "Sign in to access Liked Tracks",
    likes_signin_sub: "Authorize with one click in your browser or choose your browser method in Account Settings.",
    playlists_signin_title: "Sign in to browse Playlists",
    playlists_signin_sub: "Authorize with one click in your browser or choose your browser method in Account Settings.",
    signin_with_soundcloud: "Sign in with SoundCloud",
    account_settings_btn: "Account Settings",
    likes_title: "Liked Tracks",
    likes_refresh_tip: "Refresh liked tracks",
    likes_filter_hint: "Filter liked tracks...",
    likes_empty_match_title: "No matching liked tracks",
    likes_empty_match_sub: "Try clearing the filter or refreshing your library.",
    load_more_likes: "Load More Likes",
    playlists_title: "Playlists",
    playlists_refresh_tip: "Refresh playlists",
    playlists_empty_title: "No playlists found",
    playlists_empty_sub: "Create or like playlists on SoundCloud, then refresh.",
    playlist_badge: "PLAYLIST",
    album_badge: "ALBUM",
    play_playlist_tip: "Play playlist",
    play_btn: "Play",
    shuffle_btn: "Shuffle",
    clear_btn: "Clear",
    queue_title: "Queue",
    queue_empty_title: "Your queue is empty",
    queue_empty_sub: "Play any track from Search, Liked Tracks, or Playlists to populate the queue.",
    like_tip: "Like",
    unlike_tip: "Unlike",
    add_to_queue_tip: "Add to queue",
    remove_from_queue_tip: "Remove from queue",

    artist_fallback_name: "Artist",
    artist_profile_header: "Artist Profile",
    back_tip: "Back",
    refresh_profile_tip: "Refresh profile",
    open_in_browser_tip: "Open profile in browser",
    retry_btn: "Retry",
    loading_profile: "Loading profile from SoundCloud...",
    creator_badge: "CREATOR",
    verified_badge: "VERIFIED",
    play_popular_btn: "Play Popular",
    updating_btn: "Updating...",
    following_btn: "Following",
    follow_btn: "Follow",
    prof_popular_label: "Popular",
    prof_tracks_label: "Tracks",
    prof_playlists_label: "Playlists & Albums",
    prof_likes_label: "Likes",
    prof_no_tracks_title: "No tracks found",
    prof_no_tracks_sub: "This creator has no public tracks yet.",
    prof_no_uploads_title: "No tracks uploaded",
    prof_no_uploads_sub: "This creator hasn't posted any public tracks.",
    prof_no_playlists_title: "No public playlists or albums",
    prof_no_playlists_sub: "This creator has no public playlists or albums.",
    prof_no_likes_title: "No public liked tracks",
    prof_no_likes_sub: "This creator's likes are empty or private.",

    now_playing_upper: "NOW PLAYING",
    now_playing_tip: "Now Playing",
    close_now_playing_tip: "Close Now Playing",
    close_now_playing_esc_tip: "Close Now Playing (Esc)",
    nothing_playing: "Nothing playing yet",
    up_next: "Up Next",
    clear_queue_tip: "Clear queue",
    shuffle_upcoming_tip: "Shuffle upcoming",
    like_track_tip: "Like track",
    unlike_track_tip: "Unlike track",
    copy_sc_link_tip: "Copy SoundCloud link",
    ready_to_play: "Ready to play SoundCloud",
    play_space_tip: "Play (Space)",
    pause_space_tip: "Pause (Space)",
    prev_tip: "Previous (Ctrl+Left)",
    next_tip: "Next (Ctrl+Right)",
    shuffle_tip: "Shuffle",
    mute_tip: "Mute",
    unmute_tip: "Unmute",
    audio_eq_speed_tip: "Audio, Equalizer & Speed",

    win_minimize: "Minimize",
    win_maximize: "Maximize",
    win_restore: "Restore",
    win_close: "Close",
    tray_hide: "Hide MotlySCL",
    tray_show: "Show MotlySCL",
    tray_play_pause: "Play / Pause",
    tray_play: "Play",
    tray_pause: "Pause",
    tray_next: "Next Track",
    tray_prev: "Previous Track",
    tray_quit: "Quit",

    settings_title: "Settings",
    tab_audio: "Audio",
    tab_equalizer: "Equalizer",
    tab_appearance: "Appearance",
    tab_storage: "Storage & Cache",
    tab_account: "Account & General",
    tab_about: "About",
    audio_device_title: "Audio Output Device",
    audio_device_sub: "Switch soundcards or headphones live without restarting playback.",
    system_default: "System Default",
    rescan_devices_tip: "Rescan audio output devices",
    default_endpoint_note: "Using active OS default audio endpoint.",
    stream_quality_title: "Streaming Quality & Speed",
    stream_quality_sub: "Control non-DRM 256kbps AAC preference and playback rate. Widevine/PlayReady DRM tracks play a 30s preview.",
    prefer_hq_title: "Prefer High-Bitrate AAC (256kbps Non-DRM Go+)",
    prefer_hq_sub: "Requests 256kbps/160kbps AAC on tracks without Widevine/PlayReady CENC DRM.",
    preview_badge_tip: "Playing 30s official SoundCloud preview — full track uses Widevine/PlayReady DRM (requires browser CDM) or requires Go+.",
    preview_now_playing_note: "30s Official Preview · Full track locked by Widevine/PlayReady DRM",
    preview_toast: "Playing 30s official preview (Widevine/PlayReady DRM track)",
    eq_title: "10-Band Graphic Equalizer",
    eq_sub: "Pure-Rust RBJ biquad filter bank applied live with zero restart and click-free gliding.",
    eq_enable: "Enable Equalizer",
    eq_anti_clip: "Auto-Headroom (Anti-Clip)",
    lang_card_title: "Language / Ngôn ngữ",
    lang_card_sub: "Switch the interface language between English and Tiếng Việt.",
    backdrop_title: "Backdrop Style",
    backdrop_sub: "Choose between animated 3-color cover art or ultra-low-power static themes.",
    accent_title: "Accent Color",
    accent_sub: "Automatically adapt to the active track cover or pin a fixed accent color.",
    density_title: "Interface Density & Window Chrome",
    density_sub: "Tune track list compactness and custom frameless window header.",
    compact_rows_title: "Compact Track Rows",
    compact_rows_sub: "Fit more tracks on screen with tighter 48px row height.",
    frameless_title: "Frameless Integrated Titlebar",
    frameless_sub: "Replaces the OS titlebar with integrated window controls (takes effect on next launch).",
    cache_title: "Streaming Audio Disk Cache",
    cache_sub: "Tracks stream through disk cache so RAM stays flat without buffering full audio files.",
    clear_cache_btn: "Clear Cache",
    cache_limit_title: "Maximum Disk Cache Limit (LRU)",
    tray_card_title: "System Tray & Window Behavior",
    tray_card_sub: "Keep music playing in the background at near-zero CPU when closing the window.",
    close_to_tray_title: "Minimize to System Tray on Close",
    close_to_tray_sub: "Clicking the close button hides MotlySCL to the system tray instead of exiting.",
    about_desc: "Ultra-lightweight pure Native Rust SoundCloud client for Windows.",
    about_engine: "Engine: winit + glutin + egui_glow (OpenGL) + rodio/symphonia + rustls (zero Electron, zero WebView2).",
    about_config_prefix: "Config file:",
    about_cache_prefix: "Audio cache:",
    about_crash_prefix: "Crash log:",
    about_license: "Open Source under GPL-3.0 License. Core API & auth logic adapted from LazerProOk1/soundcloud_mod (MIT License).",

    account_card_title: "SoundCloud Account",
    account_card_sub: "Select your browser below for the easiest, safest sign-in experience.",
    browser_tab_chromium: "Chrome / Edge / Brave & Others",
    browser_tab_firefox: "Firefox / Zen / LibreWolf",
    browser_tab_manual: "Manual Token (F12)",
    recommended_badge: "RECOMMENDED",
    chromium_heading: "1-Click Browser Authorization (Chrome, Edge, Brave, Opera, Cốc Cốc & All Browsers)",
    chromium_desc: "Sign in safely through Motly Auth API (motlysuana.org). Your default browser opens SoundCloud's official Allow screen — no DevTools or cookie copying required. Chromium browsers (v127+) encrypt cookies with App-Bound protection, so 1-click OAuth is recommended.",
    signin_browser_allow_btn: "Sign in with SoundCloud (Browser Allow)",
    connecting_btn: "Connecting...",
    use_backup_server_btn: "Use Backup Auth Server",
    gateway_hint: "Primary API: motlysuana.org (OAuth 2.1 + PKCE) · Automatic fallback to backup servers if unreachable",
    waiting_browser_allow: "Waiting for 'Allow' confirmation in your browser...",
    server_motly_badge: "Server: motlysuana.org",
    server_backup_badge: "Server: Backup OAuth",
    open_link_btn: "Open Link",
    copy_link_btn: "Copy Link",
    cancel_btn: "Cancel",
    firefox_heading: "Instant Cookie Import (Firefox, Zen Browser, LibreWolf, Floorp, Waterfox)",
    firefox_step1: "1. Make sure you are signed in to soundcloud.com in Firefox, Zen, LibreWolf, Floorp, or Waterfox.",
    firefox_step2: "2. Click below to read a safe temporary copy of cookies.sqlite and unlock Direct api-v2 (non-DRM 256kbps AAC; Widevine tracks play 30s preview).",
    import_firefox_btn: "Auto-Import Firefox / Zen Cookie",
    firefox_fallback_oauth_btn: "Use 1-Click Browser Allow Instead",
    manual_heading: "Direct oauth_token / Smart Paste (Any Browser via DevTools F12)",
    manual_step1: "1. Open soundcloud.com and sign in with your account.",
    manual_step2: "2. Press F12 -> Application (Chrome/Edge/Brave) or Storage (Firefox) -> Cookies -> https://soundcloud.com.",
    manual_step3: "3. Copy the oauth_token cookie (starts with 2-...), or paste a Cookie header / cURL / JSON snippet below:",
    show_token_btn: "Show",
    hide_token_btn: "Hide",
    clear_input_btn: "Clear",
    verifying_btn: "Verifying...",
    signin_btn: "Sign In",
    view_profile_btn: "View Profile",
    sync_library_btn: "Sync Library",
    sign_out_btn: "Sign Out",
    standard_account: "Standard Account",
    mode_direct_api: "Direct api-v2",
    mode_motly_oauth: "Motly Auth (motlysuana.org)",
    mode_backup_oauth: "Backup OAuth",
    mode_signed_in: "Signed In",

    toast_opening_browser: "Opening SoundCloud sign-in via motlysuana.org in your browser...",
    toast_opening_backup_browser: "Opening SoundCloud sign-in via backup server in your browser...",
    toast_oauth_cancelled: "Browser sign-in cancelled",
    toast_cookie_imported: "Imported Firefox / Zen session cookie, verifying...",
    toast_cookie_not_found: "No SoundCloud cookie found in Firefox/Zen profiles — use Browser Allow login instead.",
    err_invalid_token: "Invalid token format. Paste oauth_token, Cookie header, cURL, or use Browser Allow sign-in.",
    toast_signed_out: "Signed out",
    toast_signin_to_follow: "Sign in to follow creators",
    toast_signin_to_like: "Sign in to like tracks",
    toast_queue_shuffled: "Queue shuffled",
    toast_link_copied: "Link copied to clipboard",
    toast_track_link_copied: "Track link copied",
    toast_syncing_library: "Syncing SoundCloud library...",

    // [audio]
    lyrics_tab: "Lyrics",
    lyrics_loading: "Fetching synced lyrics from LRCLib...",
    lyrics_empty_title: "No lyrics found",
    lyrics_empty_sub: "LRCLib does not have synced or plain lyrics for this track yet.",
    lyrics_instrumental: "Instrumental track",
    lyrics_synced_badge: "SYNCED",
    lyrics_plain_badge: "PLAIN",
    lyrics_seek_tip: "Click to jump to this line",
    sleep_timer_title: "Sleep Timer",
    sleep_timer_sub: "Gently fades out playback before pausing automatically — works even when hidden to the System Tray.",
    sleep_end_of_track: "End of track",
    sleep_cancel: "Cancel timer",
    sleep_eot_short: "EOT",
    keep_pitch_title: "Lock Pitch (Time-Stretch)",
    keep_pitch_sub: "Preserves original vocals & musical key when changing speed. Turn off for tape-style Nightcore / Slowed pitch shift.",
    speed_normal_chip: "Normal 1.0×",
    speed_nightcore_chip: "Nightcore 1.25×",
    speed_slowed_chip: "Slowed 0.85×",
    dsp_transitions_title: "Loudness & Track Transitions",
    dsp_transitions_sub: "Real-time peak-limited loudness levelling, sample-accurate gapless playback, and smooth equal-power crossfade.",
    normalize_vol_title: "Normalize Volume",
    normalize_vol_sub: "Balances quiet and loud uploads automatically with an instant-attack anti-clipping limiter.",
    gapless_title: "Gapless Playback & Pre-Buffer",
    gapless_sub: "Pre-buffers the upcoming queue track ~15s early so transitions have zero network gap.",
    eq_custom_placeholder: "Custom preset name...",
    eq_save_preset_btn: "Save Preset",
    eq_rename_btn: "Rename",
    eq_delete_btn: "Delete",
    eq_save_rename_btn: "Save",
    // [smart-crossfade]
    smart_crossfade_title: "Smart Crossfade (Auto Silence Trim & Bass Swap)",
    smart_crossfade_sub: "Apple Music-style transitions: skips dead intro/outro silence automatically and ducks outgoing bass so beats never clash.",
    xf_chip_off: "Off (Gapless 0s)",
    xf_chip_auto_smart: "Auto Smart 5s",
    // [opt-07]
    low_spec_title: "Low-Spec / Potato PC Mode",
    low_spec_sub: "Disables blur shadows, glass meshes, animated backdrops, and high-rate repaints for smooth 60 FPS on old iGPUs.",
    // [ytm-search]
    search_placeholder_links: "Search songs, artists, or paste Spotify / YouTube / SoundCloud link...",
    search_source_ytm: "YT Music (Official)",
    search_source_sc: "SoundCloud",
    search_source_ytm_tip: "Official song & artist metadata via YouTube Music, streamed from SoundCloud",
    search_source_sc_tip: "Raw SoundCloud catalog search (remixes, DJ sets & indie uploads)",
    search_empty_title_ytm: "Search Official Songs & Playlists",
    search_empty_sub_ytm: "Finds original artists via YouTube Music — or paste a Spotify / YouTube / SoundCloud link.",
    // [native-adblock]
    adblock_card_title: "Native Ad & Promo Shield",
    adblock_card_sub: "Lock-free pure Native Rust stream & catalog filter — strips HLS ad-pods, tracking beacons, and prioritizes official uploads over covers.",
    adblock_toggle_title: "Block Audio Ads, HLS Ad-Pods & Promoted Tracks",
    adblock_toggle_sub: "Strips #EXT-X-CUE-OUT / SCTE-35 / Interstitial HLS ad breaks, ad CDN hosts, and sponsored spam stubs with zero overhead.",
    hide_previews_title: "Hide 30s Go+ Preview-Only Tracks in Search",
    hide_previews_sub: "Filters out locked 30-second Go+ snippets from search results so playback never cuts off at 0:30.",
};

static VIETNAMESE_STRINGS: Strings = Strings {
    nav_search: "Tìm kiếm",
    nav_likes: "Bài đã thích",
    nav_playlists: "Danh sách phát",
    nav_queue: "Hàng đợi",
    nav_settings: "Cài đặt",
    sidebar_playlists_header: "DANH SÁCH PHÁT",
    sidebar_expand: "Mở rộng thanh bên",
    sidebar_collapse: "Thu gọn thanh bên",

    search_placeholder: "Tìm bài hát, nghệ sĩ, bản remix...",
    search_clear: "Xóa tìm kiếm",
    account_signin_tip: "Đăng nhập SoundCloud",
    account_settings_suffix: "Cài đặt tài khoản",
    search_tab_tracks: "Bài hát",
    search_tab_users: "Nghệ sĩ & Người dùng",
    search_users_empty_title: "Tìm Nghệ sĩ & Nhà sáng tạo",
    search_users_empty_sub: "Tìm theo tên hiển thị hoặc handle của nghệ sĩ, sau đó bấm vào thẻ để khám phá nhạc của họ.",
    search_empty_title: "Tìm kiếm trên SoundCloud",
    search_empty_sub: "Nhấn Enter hoặc Ctrl+F để tìm bài hát, nghệ sĩ và DJ set.",
    search_results_label: "Kết quả tìm kiếm",
    search_users_label: "Nghệ sĩ & Người dùng",
    play_all: "Phát tất cả",
    load_more: "Tải thêm",
    loading: "Đang tải...",

    likes_signin_title: "Đăng nhập để xem Bài đã thích",
    likes_signin_sub: "Cấp quyền 1 chạm trên trình duyệt hoặc chọn cách đăng nhập theo trình duyệt trong Cài đặt tài khoản.",
    playlists_signin_title: "Đăng nhập để duyệt Danh sách phát",
    playlists_signin_sub: "Cấp quyền 1 chạm trên trình duyệt hoặc chọn cách đăng nhập theo trình duyệt trong Cài đặt tài khoản.",
    signin_with_soundcloud: "Đăng nhập SoundCloud",
    account_settings_btn: "Cài đặt tài khoản",
    likes_title: "Bài đã thích",
    likes_refresh_tip: "Làm mới bài đã thích",
    likes_filter_hint: "Lọc nhanh bài đã thích...",
    likes_empty_match_title: "Không có bài đã thích phù hợp",
    likes_empty_match_sub: "Thử xóa bộ lọc hoặc làm mới thư viện của bạn.",
    load_more_likes: "Tải thêm bài đã thích",
    playlists_title: "Danh sách phát",
    playlists_refresh_tip: "Làm mới danh sách phát",
    playlists_empty_title: "Chưa có danh sách phát",
    playlists_empty_sub: "Hãy tạo hoặc thích danh sách phát trên SoundCloud rồi làm mới.",
    playlist_badge: "DANH SÁCH PHÁT",
    album_badge: "ALBUM",
    play_playlist_tip: "Phát danh sách",
    play_btn: "Phát",
    shuffle_btn: "Trộn bài",
    clear_btn: "Xóa hết",
    queue_title: "Hàng đợi",
    queue_empty_title: "Hàng đợi đang trống",
    queue_empty_sub: "Phát bất kỳ bài nào từ Tìm kiếm, Bài đã thích hoặc Danh sách phát để thêm vào hàng đợi.",
    like_tip: "Thích",
    unlike_tip: "Bỏ thích",
    add_to_queue_tip: "Thêm vào hàng đợi",
    remove_from_queue_tip: "Xóa khỏi hàng đợi",

    artist_fallback_name: "Nghệ sĩ",
    artist_profile_header: "Hồ sơ Nghệ sĩ",
    back_tip: "Quay lại",
    refresh_profile_tip: "Làm mới hồ sơ",
    open_in_browser_tip: "Mở hồ sơ trên trình duyệt",
    retry_btn: "Thử lại",
    loading_profile: "Đang tải hồ sơ từ SoundCloud...",
    creator_badge: "NGHỆ SĨ",
    verified_badge: "ĐÃ XÁC MINH",
    play_popular_btn: "Phát nổi bật",
    updating_btn: "Đang cập nhật...",
    following_btn: "Đang theo dõi",
    follow_btn: "Theo dõi",
    prof_popular_label: "Nổi bật",
    prof_tracks_label: "Bài hát",
    prof_playlists_label: "Playlist & Album",
    prof_likes_label: "Đã thích",
    prof_no_tracks_title: "Không tìm thấy bài hát",
    prof_no_tracks_sub: "Nghệ sĩ này chưa có bài hát công khai nào.",
    prof_no_uploads_title: "Chưa có bài hát đăng tải",
    prof_no_uploads_sub: "Nghệ sĩ này chưa đăng bài hát công khai nào.",
    prof_no_playlists_title: "Chưa có playlist hoặc album công khai",
    prof_no_playlists_sub: "Nghệ sĩ này chưa có playlist hay album công khai.",
    prof_no_likes_title: "Chưa có bài đã thích công khai",
    prof_no_likes_sub: "Danh sách thích của nghệ sĩ này đang trống hoặc để riêng tư.",

    now_playing_upper: "ĐANG PHÁT",
    now_playing_tip: "Đang phát",
    close_now_playing_tip: "Đóng Đang phát",
    close_now_playing_esc_tip: "Đóng Đang phát (Esc)",
    nothing_playing: "Chưa có bài hát nào đang phát",
    up_next: "Tiếp theo",
    clear_queue_tip: "Xóa hàng đợi",
    shuffle_upcoming_tip: "Trộn danh sách tiếp theo",
    like_track_tip: "Thích bài hát",
    unlike_track_tip: "Bỏ thích bài hát",
    copy_sc_link_tip: "Sao chép liên kết SoundCloud",
    ready_to_play: "Sẵn sàng phát nhạc SoundCloud",
    play_space_tip: "Phát (Space)",
    pause_space_tip: "Tạm dừng (Space)",
    prev_tip: "Bài trước (Ctrl+Left)",
    next_tip: "Bài sau (Ctrl+Right)",
    shuffle_tip: "Phát ngẫu nhiên",
    mute_tip: "Tắt tiếng",
    unmute_tip: "Bật tiếng",
    audio_eq_speed_tip: "Âm thanh, Equalizer & Tốc độ",

    win_minimize: "Thu nhỏ",
    win_maximize: "Phóng to",
    win_restore: "Khôi phục",
    win_close: "Đóng",
    tray_hide: "Ẩn MotlySCL",
    tray_show: "Hiện MotlySCL",
    tray_play_pause: "Phát / Tạm dừng",
    tray_play: "Phát",
    tray_pause: "Tạm dừng",
    tray_next: "Bài tiếp theo",
    tray_prev: "Bài trước",
    tray_quit: "Thoát",

    settings_title: "Cài đặt",
    tab_audio: "Âm thanh",
    tab_equalizer: "Equalizer",
    tab_appearance: "Giao diện",
    tab_storage: "Bộ nhớ đệm",
    tab_account: "Tài khoản & Chung",
    tab_about: "Giới thiệu",
    audio_device_title: "Thiết bị đầu ra âm thanh",
    audio_device_sub: "Chuyển đổi card âm thanh hoặc tai nghe trực tiếp không cần khởi động lại.",
    system_default: "Mặc định hệ thống",
    rescan_devices_tip: "Quét lại thiết bị âm thanh",
    default_endpoint_note: "Đang dùng thiết bị âm thanh mặc định của hệ điều hành.",
    stream_quality_title: "Chất lượng phát & Tốc độ",
    stream_quality_sub: "Điều chỉnh ưu tiên 256kbps AAC (bài không khóa DRM) và tốc độ phát. Bài khóa Widevine/PlayReady phát thử 30s.",
    prefer_hq_title: "Ưu tiên AAC chất lượng cao (256kbps Go+ không DRM)",
    prefer_hq_sub: "Yêu cầu luồng 256kbps/160kbps AAC trên các bài không dính khóa Widevine/PlayReady CENC DRM.",
    preview_badge_tip: "Đang phát bản nghe thử 30s chính chủ — bài gốc dùng khóa Widevine/PlayReady DRM (cần trình duyệt có CDM) hoặc yêu cầu Go+.",
    preview_now_playing_note: "Bản nghe thử 30s · Bài gốc khóa Widevine/PlayReady DRM",
    preview_toast: "Đang phát bản nghe thử 30s (bài khóa Widevine/PlayReady DRM)",
    eq_title: "Bộ cân bằng đồ họa 10 dải (Equalizer)",
    eq_sub: "Bộ lọc RBJ biquad thuần Rust áp dụng tức thì không gián đoạn và chuyển mượt không tiếng lách tách.",
    eq_enable: "Bật Equalizer",
    eq_anti_clip: "Tự động chống méo (Anti-Clip)",
    lang_card_title: "Ngôn ngữ / Language",
    lang_card_sub: "Chuyển đổi ngôn ngữ giao diện giữa Tiếng Anh (English) và Tiếng Việt.",
    backdrop_title: "Kiểu nền động",
    backdrop_sub: "Chọn giữa nền động 3 màu trích xuất từ ảnh bìa hoặc nền tĩnh siêu tiết kiệm pin.",
    accent_title: "Màu nhấn giao diện",
    accent_sub: "Tự động đồng bộ màu theo ảnh bìa bài đang phát hoặc ghim màu cố định.",
    density_title: "Mật độ giao diện & Thanh tiêu đề",
    density_sub: "Điều chỉnh độ thoáng danh sách bài hát và thanh tiêu đề không viền.",
    compact_rows_title: "Hàng bài hát thu gọn",
    compact_rows_sub: "Hiển thị nhiều bài hát hơn trên màn hình với chiều cao hàng 48px.",
    frameless_title: "Thanh tiêu đề tích hợp không viền",
    frameless_sub: "Thay thanh tiêu đề hệ điều hành bằng cụm nút điều khiển tích hợp (áp dụng ở lần mở sau).",
    cache_title: "Bộ nhớ đệm đĩa phát nhạc",
    cache_sub: "Bài hát phát qua bộ nhớ đệm đĩa giúp RAM luôn gọn nhẹ, không ôm toàn bộ tệp âm thanh.",
    clear_cache_btn: "Xóa bộ đệm",
    cache_limit_title: "Giới hạn bộ nhớ đệm tối đa (LRU)",
    tray_card_title: "Khay hệ thống & Hành vi cửa sổ",
    tray_card_sub: "Giữ nhạc phát nền ở mức ~0% CPU khi bấm đóng cửa sổ.",
    close_to_tray_title: "Thu nhỏ xuống khay hệ thống khi bấm Đóng",
    close_to_tray_sub: "Bấm nút đóng sẽ ẩn MotlySCL xuống khay hệ thống thay vì thoát hẳn ứng dụng.",
    about_desc: "Trình nghe nhạc SoundCloud thuần Native Rust siêu nhẹ cho Windows.",
    about_engine: "Nhân xử lý: winit + glutin + egui_glow (OpenGL) + rodio/symphonia + rustls (không Electron, không WebView2).",
    about_config_prefix: "Tệp cấu hình:",
    about_cache_prefix: "Đệm âm thanh:",
    about_crash_prefix: "Nhật ký lỗi:",
    about_license: "Mã nguồn mở giấy phép GPL-3.0. Logic API & xác thực nền tảng tham khảo từ LazerProOk1/soundcloud_mod (MIT).",

    account_card_title: "Tài khoản SoundCloud",
    account_card_sub: "Chọn trình duyệt bạn đang sử dụng bên dưới để được hướng dẫn đăng nhập nhanh và an toàn nhất.",
    browser_tab_chromium: "Chrome / Edge / Brave & Khác",
    browser_tab_firefox: "Firefox / Zen / LibreWolf",
    browser_tab_manual: "Nhập Token (F12)",
    recommended_badge: "KHUYÊN DÙNG",
    chromium_heading: "Đăng nhập 1-Click qua Trình duyệt (Chrome, Edge, Brave, Opera, Cốc Cốc & Mọi trình duyệt)",
    chromium_desc: "Đăng nhập an toàn qua máy chủ chính thức Motly Auth API (motlysuana.org). Trình duyệt sẽ mở trang xác nhận Allow của SoundCloud — không cần mở F12 hay sao chép cookie. Chrome/Edge (v127+) khóa cookie bằng App-Bound Encryption nên đăng nhập 1-click là tối ưu nhất.",
    signin_browser_allow_btn: "Đăng nhập SoundCloud (Browser Allow)",
    connecting_btn: "Đang kết nối...",
    use_backup_server_btn: "Dùng máy chủ dự phòng",
    gateway_hint: "Máy chủ chính: motlysuana.org (OAuth 2.1 + PKCE) · Tự động chuyển sang máy chủ dự phòng nếu gặp lỗi kết nối",
    waiting_browser_allow: "Đang chờ bạn bấm 'Allow' xác nhận trên trình duyệt...",
    server_motly_badge: "Máy chủ: motlysuana.org",
    server_backup_badge: "Máy chủ: Dự phòng (Backup)",
    open_link_btn: "Mở lại liên kết",
    copy_link_btn: "Sao chép liên kết",
    cancel_btn: "Hủy",
    firefox_heading: "Nhập Cookie tức thì (Firefox, Zen Browser, LibreWolf, Floorp, Waterfox)",
    firefox_step1: "1. Đảm bảo bạn đã đăng nhập sẵn soundcloud.com trên Firefox, Zen, LibreWolf, Floorp hoặc Waterfox.",
    firefox_step2: "2. Bấm nút bên dưới để đọc bản sao tạm an toàn của cookies.sqlite, mở khóa Direct api-v2 (256kbps AAC cho bài không khóa Widevine; bài khóa DRM phát 30s preview).",
    import_firefox_btn: "Tự động nhập Cookie Firefox / Zen",
    firefox_fallback_oauth_btn: "Dùng đăng nhập 1-Click trình duyệt",
    manual_heading: "Nhập trực tiếp oauth_token / Dán thông minh (Mọi trình duyệt qua F12)",
    manual_step1: "1. Mở soundcloud.com trên trình duyệt và đăng nhập tài khoản của bạn.",
    manual_step2: "2. Nhấn F12 -> Application (Chrome/Edge/Brave) hoặc Storage (Firefox) -> Cookies -> https://soundcloud.com.",
    manual_step3: "3. Sao chép giá trị oauth_token (bắt đầu bằng 2-...), hoặc dán cả chuỗi Cookie / lệnh cURL / JSON vào ô bên dưới:",
    show_token_btn: "Hiện",
    hide_token_btn: "Ẩn",
    clear_input_btn: "Xóa",
    verifying_btn: "Đang xác thực...",
    signin_btn: "Đăng nhập",
    view_profile_btn: "Xem hồ sơ",
    sync_library_btn: "Đồng bộ thư viện",
    sign_out_btn: "Đăng xuất",
    standard_account: "Tài khoản Tiêu chuẩn",
    mode_direct_api: "Direct api-v2",
    mode_motly_oauth: "Motly Auth (motlysuana.org)",
    mode_backup_oauth: "OAuth Dự phòng",
    mode_signed_in: "Đã đăng nhập",

    toast_opening_browser: "Đang mở trang đăng nhập SoundCloud qua motlysuana.org...",
    toast_opening_backup_browser: "Đang mở trang đăng nhập SoundCloud qua máy chủ dự phòng...",
    toast_oauth_cancelled: "Đã hủy đăng nhập qua trình duyệt",
    toast_cookie_imported: "Đã nhập cookie từ Firefox / Zen, đang xác thực...",
    toast_cookie_not_found: "Không tìm thấy cookie SoundCloud trong Firefox/Zen — hãy dùng đăng nhập 1-Click Browser Allow.",
    err_invalid_token: "Định dạng token không hợp lệ. Hãy dán oauth_token, Cookie header, cURL hoặc dùng Browser Allow.",
    toast_signed_out: "Đã đăng xuất",
    toast_signin_to_follow: "Hãy đăng nhập để theo dõi nghệ sĩ",
    toast_signin_to_like: "Hãy đăng nhập để thích bài hát",
    toast_queue_shuffled: "Đã trộn hàng đợi",
    toast_link_copied: "Đã sao chép liên kết",
    toast_track_link_copied: "Đã sao chép liên kết bài hát",
    toast_syncing_library: "Đang đồng bộ thư viện SoundCloud...",

    // [audio]
    lyrics_tab: "Lời bài hát",
    lyrics_loading: "Đang tải lời bài hát đồng bộ từ LRCLib...",
    lyrics_empty_title: "Chưa có lời bài hát",
    lyrics_empty_sub: "LRCLib hiện chưa có lời đồng bộ hoặc văn bản cho bài hát này.",
    lyrics_instrumental: "Bản nhạc không lời",
    lyrics_synced_badge: "ĐỒNG BỘ",
    lyrics_plain_badge: "VĂN BẢN",
    lyrics_seek_tip: "Bấm để tua đến câu này",
    sleep_timer_title: "Hẹn giờ tắt nhạc",
    sleep_timer_sub: "Giảm dần âm lượng êm ái trước khi tự động tạm dừng — hoạt động cả khi ẩn xuống khay hệ thống.",
    sleep_end_of_track: "Hết bài hiện tại",
    sleep_cancel: "Hủy hẹn giờ",
    sleep_eot_short: "Hết bài",
    keep_pitch_title: "Giữ nguyên cao độ (Lock Pitch)",
    keep_pitch_sub: "Giữ nguyên giọng hát và tông nhạc gốc khi đổi tốc độ. Tắt để đổi cao độ kiểu Nightcore / Slowed.",
    speed_normal_chip: "Chuẩn 1.0×",
    speed_nightcore_chip: "Nightcore 1.25×",
    speed_slowed_chip: "Slowed 0.85×",
    dsp_transitions_title: "Chuẩn hóa âm lượng & Chuyển bài",
    dsp_transitions_sub: "Cân bằng âm lượng chống vỡ tiếng thời gian thực, phát nối tiếp không khoảng lặng và chuyển mượt Crossfade.",
    normalize_vol_title: "Chuẩn hóa âm lượng",
    normalize_vol_sub: "Tự động cân bằng bài nhỏ và bài lớn kèm bộ giới hạn chống méo tiếng tức thì.",
    gapless_title: "Phát liền mạch (Gapless) & Đệm trước",
    gapless_sub: "Tải đệm trước bài tiếp theo ~15 giây để chuyển bài tức thì không độ trễ mạng.",
    eq_custom_placeholder: "Tên cấu hình EQ mới...",
    eq_save_preset_btn: "Lưu EQ",
    eq_rename_btn: "Đổi tên",
    eq_delete_btn: "Xóa",
    eq_save_rename_btn: "Lưu",
    // [smart-crossfade]
    smart_crossfade_title: "Crossfade thông minh (Tự cắt khoảng lặng & Đảo Bass)",
    smart_crossfade_sub: "Chuyển bài chuẩn Apple Music: tự động bỏ khoảng lặng đầu/cuối bài và hạ dải trầm bài cũ để nhịp bass không chồng chéo.",
    xf_chip_off: "Tắt (Gapless 0s)",
    xf_chip_auto_smart: "Tự động Smart 5s",
    // [opt-07]
    low_spec_title: "Chế độ Máy yếu (Siêu mượt)",
    low_spec_sub: "Tắt đổ bóng mờ, lớp kính đa giác, nền động và giảm tần suất vẽ lại để mượt 60 FPS trên iGPU đời cũ.",
    // [ytm-search]
    search_placeholder_links: "Tìm bài hát, nghệ sĩ hoặc dán link Spotify / YouTube / SoundCloud...",
    search_source_ytm: "YT Music (Chính thức)",
    search_source_sc: "SoundCloud",
    search_source_ytm_tip: "Chuẩn tên bài & ca sĩ gốc từ YouTube Music, phát luồng nhạc từ SoundCloud",
    search_source_sc_tip: "Tìm trực tiếp trên SoundCloud (bản remix, DJ set & nhạc indie)",
    search_empty_title_ytm: "Tìm bài hát & Playlist chính thức",
    search_empty_sub_ytm: "Ưu tiên bản gốc chính chủ từ YouTube Music — hoặc dán link Spotify / YouTube / SoundCloud.",
    // [native-adblock]
    adblock_card_title: "Chặn Quảng cáo & Bản nhá hàng 30s",
    adblock_card_sub: "Bộ lọc luồng phát & tìm kiếm thuần Native Rust không khóa — cắt quảng cáo HLS, chặn tracker và ưu tiên bản gốc chính chủ lên trên nhạc cover.",
    adblock_toggle_title: "Chặn Quảng cáo Âm thanh, HLS Ad-Pods & Bài tài trợ",
    adblock_toggle_sub: "Loại bỏ đoạn chèn quảng cáo HLS (#EXT-X-CUE-OUT / SCTE-35), máy chủ quảng cáo và bài rác quảng bá với độ trễ bằng 0.",
    hide_previews_title: "Ẩn bài nhá hàng 30s (Go+ Preview) khi Tìm kiếm",
    hide_previews_sub: "Lọc bỏ các bản nghe thử 30 giây bị khóa Go+ khỏi kết quả tìm kiếm để không bị ngắt nhạc giữa chừng ở 0:30.",
};

static CHINESE_STRINGS: Strings = Strings {
    nav_search: "搜索",
    nav_likes: "我喜欢的歌曲",
    nav_playlists: "播放列表",
    nav_queue: "播放队列",
    nav_settings: "设置",
    sidebar_playlists_header: "播放列表",
    sidebar_expand: "展开侧边栏",
    sidebar_collapse: "收起侧边栏",
    search_placeholder: "搜索歌曲、艺人、混音版本……",
    search_clear: "清除搜索",
    account_signin_tip: "登录 SoundCloud",
    account_settings_suffix: "账户设置",
    search_tab_tracks: "歌曲",
    search_tab_users: "艺人与用户",
    search_users_empty_title: "查找艺人与创作者",
    search_users_empty_sub: "输入艺人账号名或显示名称进行搜索，点击资料卡即可浏览其作品。",
    search_empty_title: "搜索 SoundCloud",
    search_empty_sub: "按 Enter 或 Ctrl+F 搜索歌曲、艺人和 DJ Set。",
    search_results_label: "搜索结果",
    search_users_label: "艺人与用户",
    play_all: "全部播放",
    load_more: "加载更多",
    loading: "正在加载……",
    likes_signin_title: "登录后查看我喜欢的歌曲",
    likes_signin_sub: "可在浏览器中一键授权，也可以在账户设置中选择其他登录方式。",
    playlists_signin_title: "登录后浏览播放列表",
    playlists_signin_sub: "可在浏览器中一键授权，也可以在账户设置中选择其他登录方式。",
    signin_with_soundcloud: "使用 SoundCloud 登录",
    account_settings_btn: "账户设置",
    likes_title: "我喜欢的歌曲",
    likes_refresh_tip: "刷新喜欢的歌曲",
    likes_filter_hint: "筛选已喜欢的歌曲……",
    likes_empty_match_title: "没有符合条件的歌曲",
    likes_empty_match_sub: "尝试清除筛选条件或刷新音乐库。",
    load_more_likes: "加载更多喜欢的歌曲",
    playlists_title: "播放列表",
    playlists_refresh_tip: "刷新播放列表",
    playlists_empty_title: "未找到播放列表",
    playlists_empty_sub: "请先在 SoundCloud 创建或收藏播放列表，然后刷新。",
    playlist_badge: "播放列表",
    album_badge: "专辑",
    play_playlist_tip: "播放此列表",
    play_btn: "播放",
    shuffle_btn: "随机播放",
    clear_btn: "清空",
    queue_title: "播放队列",
    queue_empty_title: "播放队列为空",
    queue_empty_sub: "从搜索结果、我喜欢的歌曲或播放列表中播放任意歌曲，即可将其加入队列。",
    like_tip: "喜欢",
    unlike_tip: "取消喜欢",
    add_to_queue_tip: "加入播放队列",
    remove_from_queue_tip: "从播放队列移除",
    artist_fallback_name: "艺人",
    artist_profile_header: "艺人资料",
    back_tip: "返回",
    refresh_profile_tip: "刷新资料",
    open_in_browser_tip: "在浏览器中打开资料",
    retry_btn: "重试",
    loading_profile: "正在从 SoundCloud 加载资料……",
    creator_badge: "创作者",
    verified_badge: "已认证",
    play_popular_btn: "播放热门作品",
    updating_btn: "正在更新……",
    following_btn: "已关注",
    follow_btn: "关注",
    prof_popular_label: "热门",
    prof_tracks_label: "歌曲",
    prof_playlists_label: "播放列表与专辑",
    prof_likes_label: "喜欢的歌曲",
    prof_no_tracks_title: "未找到歌曲",
    prof_no_tracks_sub: "该创作者目前没有公开歌曲。",
    prof_no_uploads_title: "尚未上传歌曲",
    prof_no_uploads_sub: "该创作者尚未发布任何公开歌曲。",
    prof_no_playlists_title: "没有公开的播放列表或专辑",
    prof_no_playlists_sub: "该创作者没有公开的播放列表或专辑。",
    prof_no_likes_title: "没有公开的喜欢歌曲",
    prof_no_likes_sub: "该创作者的喜欢列表为空或设置为私密。",
    now_playing_upper: "正在播放",
    now_playing_tip: "正在播放",
    close_now_playing_tip: "关闭正在播放",
    close_now_playing_esc_tip: "关闭正在播放（Esc）",
    nothing_playing: "当前没有正在播放的歌曲",
    up_next: "下一首",
    clear_queue_tip: "清空队列",
    shuffle_upcoming_tip: "随机调整后续歌曲",
    like_track_tip: "喜欢这首歌曲",
    unlike_track_tip: "取消喜欢这首歌曲",
    copy_sc_link_tip: "复制 SoundCloud 链接",
    ready_to_play: "SoundCloud 已就绪，可以开始播放",
    play_space_tip: "播放（空格）",
    pause_space_tip: "暂停（空格）",
    prev_tip: "上一首（Ctrl+左方向键）",
    next_tip: "下一首（Ctrl+右方向键）",
    shuffle_tip: "随机播放",
    mute_tip: "静音",
    unmute_tip: "取消静音",
    audio_eq_speed_tip: "音频、均衡器与播放速度",
    win_minimize: "最小化",
    win_maximize: "最大化",
    win_restore: "还原",
    win_close: "关闭",
    tray_hide: "隐藏 MotlySCL",
    tray_show: "显示 MotlySCL",
    tray_play_pause: "播放 / 暂停",
    tray_play: "播放",
    tray_pause: "暂停",
    tray_next: "下一首",
    tray_prev: "上一首",
    tray_quit: "退出",
    settings_title: "设置",
    tab_audio: "音频",
    tab_equalizer: "均衡器",
    tab_appearance: "外观",
    tab_storage: "存储与缓存",
    tab_account: "账户与常规",
    tab_about: "关于",
    audio_device_title: "音频输出设备",
    audio_device_sub: "无需重新启动播放，即可实时切换声卡或耳机。",
    system_default: "系统默认",
    rescan_devices_tip: "重新扫描音频输出设备",
    default_endpoint_note: "正在使用操作系统当前默认的音频输出设备。",
    stream_quality_title: "流媒体音质与速度",
    stream_quality_sub: "设置非 DRM 曲目的 256kbps AAC 优先级和播放速度。受 Widevine/PlayReady DRM 保护的曲目只能播放 30 秒试听。",
    prefer_hq_title: "优先使用高码率 AAC（256kbps，非 DRM Go+）",
    prefer_hq_sub: "对于未使用 Widevine/PlayReady CENC DRM 的曲目，请求 256kbps/160kbps AAC 音频流。",
    preview_badge_tip: "正在播放 SoundCloud 官方 30 秒试听；完整曲目受 Widevine/PlayReady DRM 保护（需要浏览器 CDM）或需要 Go+ 订阅。",
    preview_now_playing_note: "官方 30 秒试听 · 完整曲目受 Widevine/PlayReady DRM 限制",
    preview_toast: "正在播放官方 30 秒试听（Widevine/PlayReady DRM 曲目）",
    eq_title: "10 段图形均衡器",
    eq_sub: "采用纯 Rust 实现的 RBJ 双二阶滤波器组，可实时应用，无需重启，调节过程平滑无爆音。",
    eq_enable: "启用均衡器",
    eq_anti_clip: "自动余量控制（防止削波）",
    lang_card_title: "界面语言",
    lang_card_sub: "在简体中文、English 和 Tiếng Việt 之间切换界面语言。",
    backdrop_title: "背景样式",
    backdrop_sub: "可选择动态三色封面背景，或极低功耗的静态主题。",
    accent_title: "强调色",
    accent_sub: "自动匹配当前歌曲封面颜色，也可以固定使用指定强调色。",
    density_title: "界面密度与窗口标题栏",
    density_sub: "调整歌曲列表紧凑程度和无边框自定义窗口标题栏。",
    compact_rows_title: "紧凑歌曲列表",
    compact_rows_sub: "使用更紧凑的 48px 行高，在屏幕上显示更多歌曲。",
    frameless_title: "无边框集成标题栏",
    frameless_sub: "使用应用内窗口控制按钮替代系统标题栏（重新启动后生效）。",
    cache_title: "流媒体音频磁盘缓存",
    cache_sub: "歌曲通过磁盘缓存进行流式播放，避免将完整音频文件载入内存，从而保持较低的 RAM 占用。",
    clear_cache_btn: "清除缓存",
    cache_limit_title: "磁盘缓存上限（LRU）",
    tray_card_title: "系统托盘与窗口行为",
    tray_card_sub: "关闭窗口后仍可在后台播放音乐，并尽量保持接近 0% 的 CPU 占用。",
    close_to_tray_title: "点击关闭时最小化到系统托盘",
    close_to_tray_sub: "点击关闭按钮会将 MotlySCL 隐藏到系统托盘，而不是完全退出应用。",
    about_desc: "面向 Windows 的超轻量原生 Rust SoundCloud 音乐客户端。",
    about_engine: "引擎：winit + glutin + egui_glow（OpenGL）+ rodio/symphonia + rustls（不使用 Electron 或 WebView2）。",
    about_config_prefix: "配置文件：",
    about_cache_prefix: "音频缓存：",
    about_crash_prefix: "崩溃日志：",
    about_license: "基于 GPL-3.0 许可证开源。核心 API 与认证逻辑参考 LazerProOk1/soundcloud_mod（MIT 许可证）。",
    account_card_title: "SoundCloud 账户",
    account_card_sub: "请选择下方正在使用的浏览器，以获取简单且安全的登录指引。",
    browser_tab_chromium: "Chrome / Edge / Brave 等",
    browser_tab_firefox: "Firefox / Zen / LibreWolf",
    browser_tab_manual: "手动输入 Token（F12）",
    recommended_badge: "推荐",
    chromium_heading: "浏览器一键授权（Chrome、Edge、Brave、Opera、Cốc Cốc 及其他浏览器）",
    chromium_desc: "通过 Motly Auth API（motlysuana.org）安全登录。默认浏览器会打开 SoundCloud 官方授权页面，无需打开开发者工具或复制 Cookie。Chromium 浏览器（v127+）会使用 App-Bound 机制加密 Cookie，因此推荐使用一键 OAuth 登录。",
    signin_browser_allow_btn: "使用 SoundCloud 浏览器授权登录",
    connecting_btn: "正在连接……",
    use_backup_server_btn: "使用备用认证服务器",
    gateway_hint: "主服务器：motlysuana.org（OAuth 2.1 + PKCE）· 连接失败时自动切换到备用服务器",
    waiting_browser_allow: "正在等待浏览器中的“Allow（允许）”确认……",
    server_motly_badge: "服务器：motlysuana.org",
    server_backup_badge: "服务器：备用服务器（Backup）",
    open_link_btn: "重新打开链接",
    copy_link_btn: "复制链接",
    cancel_btn: "取消",
    firefox_heading: "快速导入 Cookie（Firefox、Zen Browser、LibreWolf、Floorp、Waterfox）",
    firefox_step1: "1. 请先在 Firefox、Zen、LibreWolf、Floorp 或 Waterfox 中登录 soundcloud.com。",
    firefox_step2: "2. 点击下方按钮，安全读取 cookies.sqlite 的临时副本并启用 Direct api-v2（非 DRM 曲目支持 256kbps AAC；受 Widevine DRM 保护的曲目播放 30 秒试听）。",
    import_firefox_btn: "自动导入 Firefox / Zen Cookie",
    firefox_fallback_oauth_btn: "改用浏览器一键授权登录",
    manual_heading: "直接输入 oauth_token / 智能粘贴（通过浏览器 F12）",
    manual_step1: "1. 在浏览器中打开 soundcloud.com 并登录账户。",
    manual_step2: "2. 按 F12 → Application（Chrome/Edge/Brave）或 Storage（Firefox）→ Cookies → https://soundcloud.com。",
    manual_step3: "3. 复制 oauth_token Cookie（以 2-... 开头），或将完整 Cookie / cURL 命令 / JSON 片段粘贴到下方：",
    show_token_btn: "显示",
    hide_token_btn: "隐藏",
    clear_input_btn: "清除",
    verifying_btn: "正在验证……",
    signin_btn: "登录",
    view_profile_btn: "查看资料",
    sync_library_btn: "同步音乐库",
    sign_out_btn: "退出登录",
    standard_account: "标准账户",
    mode_direct_api: "Direct api-v2",
    mode_motly_oauth: "Motly Auth（motlysuana.org）",
    mode_backup_oauth: "备用 OAuth",
    mode_signed_in: "已登录",
    toast_opening_browser: "正在通过浏览器打开 motlysuana.org 的 SoundCloud 登录页面……",
    toast_opening_backup_browser: "正在通过备用服务器打开 SoundCloud 登录页面……",
    toast_oauth_cancelled: "已取消浏览器登录",
    toast_cookie_imported: "已导入 Firefox / Zen 会话 Cookie，正在验证……",
    toast_cookie_not_found: "未能在 Firefox / Zen 配置文件中找到 SoundCloud Cookie，请改用浏览器授权登录。",
    err_invalid_token: "Token 格式无效。请粘贴 oauth_token、Cookie 请求头、cURL 命令，或使用浏览器授权登录。",
    toast_signed_out: "已退出登录",
    toast_signin_to_follow: "登录后才能关注创作者",
    toast_signin_to_like: "登录后才能喜欢歌曲",
    toast_queue_shuffled: "已随机调整播放队列",
    toast_link_copied: "链接已复制到剪贴板",
    toast_track_link_copied: "歌曲链接已复制",
    toast_syncing_library: "正在同步 SoundCloud 音乐库……",
    lyrics_tab: "歌词",
    lyrics_loading: "正在从 LRCLib 获取同步歌词……",
    lyrics_empty_title: "未找到歌词",
    lyrics_empty_sub: "LRCLib 暂无这首歌曲的同步歌词或普通歌词。",
    lyrics_instrumental: "纯音乐",
    lyrics_synced_badge: "已同步",
    lyrics_plain_badge: "普通歌词",
    lyrics_seek_tip: "点击跳转到这一行歌词",
    sleep_timer_title: "睡眠定时器",
    sleep_timer_sub: "自动暂停前会逐渐淡出音量；即使应用隐藏在系统托盘中也会继续生效。",
    sleep_end_of_track: "当前歌曲结束时",
    sleep_cancel: "取消定时",
    sleep_eot_short: "曲终",
    keep_pitch_title: "锁定音高（时间拉伸）",
    keep_pitch_sub: "改变播放速度时保留原始人声和调性。关闭后可使用 Nightcore / Slowed 磁带式变调效果。",
    speed_normal_chip: "正常 1.0×",
    speed_nightcore_chip: "Nightcore 1.25×",
    speed_slowed_chip: "慢速 0.85×",
    dsp_transitions_title: "响度与歌曲过渡",
    dsp_transitions_sub: "实时峰值限制响度平衡、采样级无缝播放，以及平滑的等功率淡入淡出。",
    normalize_vol_title: "响度标准化",
    normalize_vol_sub: "自动平衡音量较小和较大的上传歌曲，并使用即时响应的限幅器防止削波。",
    gapless_title: "无缝播放与预缓存",
    gapless_sub: "提前约 15 秒预缓存播放队列中的下一首歌曲，避免切歌时出现网络等待。",
    eq_custom_placeholder: "自定义预设名称……",
    eq_save_preset_btn: "保存预设",
    eq_rename_btn: "重命名",
    eq_delete_btn: "删除",
    eq_save_rename_btn: "保存",
    smart_crossfade_title: "智能淡入淡出（自动裁剪静音与低音交替）",
    smart_crossfade_sub: "采用 Apple Music 风格的歌曲过渡：自动跳过歌曲开头和结尾的静音，并降低上一首歌曲的低音，避免节拍冲突。",
    xf_chip_off: "关闭（无缝播放 0 秒）",
    xf_chip_auto_smart: "自动智能 5 秒",
    low_spec_title: "低配置电脑模式",
    low_spec_sub: "关闭模糊阴影、玻璃网格和动态背景，并降低重绘频率，让旧款集成显卡也能保持流畅。",
    search_placeholder_links: "搜索歌曲、艺人，或粘贴 Spotify / YouTube / SoundCloud 链接……",
    search_source_ytm: "YouTube Music（官方）",
    search_source_sc: "SoundCloud 曲库",
    search_source_ytm_tip: "通过 YouTube Music 获取官方歌曲和艺人信息，并使用 SoundCloud 音频流播放。",
    search_source_sc_tip: "直接搜索 SoundCloud 曲库（混音、DJ Set 和独立音乐）。",
    search_empty_title_ytm: "搜索官方歌曲与播放列表",
    search_empty_sub_ytm: "优先查找 YouTube Music 上的原版歌曲，也可以粘贴 Spotify / YouTube / SoundCloud 链接。",
    adblock_card_title: "原生广告与推广内容拦截",
    adblock_card_sub: "无锁纯原生 Rust 音频流与曲库过滤器，可移除 HLS 广告片段和跟踪信标，并优先显示官方上传版本而非翻唱版本。",
    adblock_toggle_title: "拦截音频广告、HLS 广告片段与推广歌曲",
    adblock_toggle_sub: "移除 #EXT-X-CUE-OUT / SCTE-35 / Interstitial HLS 广告片段、广告 CDN 主机及推广垃圾条目，几乎不增加额外开销。",
    hide_previews_title: "搜索时隐藏仅提供 30 秒试听的 Go+ 曲目",
    hide_previews_sub: "从搜索结果中隐藏受限的 30 秒 Go+ 试听片段，避免播放到 0:30 时突然中断。",
};

pub const fn tr(lang: Language) -> &'static Strings {
    match lang {
        Language::English => &ENGLISH_STRINGS,
        Language::Vietnamese => &VIETNAMESE_STRINGS,
        Language::Chinese => &CHINESE_STRINGS,
    }
}

pub fn tracks_count(lang: Language, count: usize) -> String {
    match lang {
        Language::English => format!("{count} tracks"),
        Language::Vietnamese => format!("{count} bài hát"),
        Language::Chinese => format!("{count} 首歌曲"),
    }
}

pub fn playlist_subtitle(lang: Language, track_count: usize, creator: &str) -> String {
    match lang {
        Language::English => format!("{track_count} tracks · {creator}"),
        Language::Vietnamese => format!("{track_count} bài hát · {creator}"),
        Language::Chinese => format!("{track_count} 首歌曲 · {creator}"),
    }
}

pub fn followers_tracks(lang: Language, followers: &str, tracks: u64) -> String {
    match lang {
        Language::English => format!("{followers} followers · {tracks} tracks"),
        Language::Vietnamese => format!("{followers} người theo dõi · {tracks} bài hát"),
        Language::Chinese => format!("{followers} 位关注者 · {tracks} 首歌曲"),
    }
}

pub fn profile_stats_line(
    lang: Language,
    followers: &str,
    following: &str,
    tracks: u64,
    likes: &str,
) -> String {
    match lang {
        Language::English => format!(
            "{followers} followers  ·  {following} following  ·  {tracks} tracks  ·  {likes} likes"
        ),
        Language::Vietnamese => format!(
            "{followers} người theo dõi  ·  {following} đang theo dõi  ·  {tracks} bài hát  ·  {likes} lượt thích"
        ),
        Language::Chinese => format!(
            "{followers} 位关注者  ·  正在关注 {following} 人  ·  {tracks} 首歌曲  ·  {likes} 次喜欢"
        ),
    }
}

pub fn view_artist_profile_tip(lang: Language, artist: &str) -> String {
    match lang {
        Language::English => format!("View {artist} profile"),
        Language::Vietnamese => format!("Xem hồ sơ {artist}"),
        Language::Chinese => format!("查看 {artist} 的资料"),
    }
}

pub fn back_to_tip(lang: Language, label: &str) -> String {
    match lang {
        Language::English => format!("Back to {label}"),
        Language::Vietnamese => format!("Quay lại {label}"),
        Language::Chinese => format!("返回{label}"),
    }
}

pub fn playback_speed_label(lang: Language, speed: f32) -> String {
    match lang {
        Language::English => format!("Playback Speed: {speed:.2}×"),
        Language::Vietnamese => format!("Tốc độ phát: {speed:.2}×"),
        Language::Chinese => format!("播放速度：{speed:.2}×"),
    }
}

pub fn brightness_label(lang: Language, pct: i32) -> String {
    match lang {
        Language::English => format!("Backdrop Brightness: {pct}%"),
        Language::Vietnamese => format!("Độ sáng nền: {pct}%"),
        Language::Chinese => format!("背景亮度：{pct}%"),
    }
}

pub fn cache_used_label(lang: Language, mb: f64, tracks: usize) -> String {
    match lang {
        Language::English => format!("{mb:.1} MB used  ·  {tracks} cached tracks"),
        Language::Vietnamese => format!("Đã dùng {mb:.1} MB  ·  {tracks} bài đã đệm"),
        Language::Chinese => format!("已使用 {mb:.1} MB  ·  已缓存 {tracks} 首歌曲"),
    }
}

pub fn cache_folder_label(lang: Language, path: &str) -> String {
    match lang {
        Language::English => format!("Folder: {path}"),
        Language::Vietnamese => format!("Thư mục: {path}"),
        Language::Chinese => format!("文件夹：{path}"),
    }
}

pub fn eq_preset_label(lang: Language, preset_key: &'static str) -> &'static str {
    match lang {
        Language::English => preset_key,
        Language::Vietnamese => match preset_key {
            "Flat" => "Phẳng (Flat)",
            "Bass Boost" => "Tăng Bass",
            "Vocal" => "Giọng hát (Vocal)",
            "Electronic" => "Điện tử (EDM)",
            "Rock" => "Rock",
            "Pop" => "Pop",
            "Acoustic" => "Acoustic",
            "Late Night" => "Nghe đêm (Late Night)",
            other => other,
        },
        Language::Chinese => match preset_key {
            "Flat" => "平直",
            "Bass Boost" => "低音增强",
            "Vocal" => "人声",
            "Electronic" => "电子音乐",
            "Rock" => "摇滚",
            "Pop" => "流行",
            "Acoustic" => "原声",
            "Late Night" => "深夜聆听",
            other => other,
        },
    }
}

pub fn signed_in_toast(lang: Language, username: &str) -> String {
    match lang {
        Language::English => format!("Signed in as {username}"),
        Language::Vietnamese => format!("Đã đăng nhập với tên {username}"),
        Language::Chinese => format!("已登录：{username}"),
    }
}

pub fn signed_in_oauth_toast(lang: Language, username: &str, is_primary: bool) -> String {
    match (lang, is_primary) {
        (Language::English, true) => {
            format!("Signed in via Motly Auth (motlysuana.org) as {username}")
        }
        (Language::English, false) => format!("Signed in via backup OAuth as {username}"),
        (Language::Vietnamese, true) => {
            format!("Đã đăng nhập qua motlysuana.org với tên {username}")
        }
        (Language::Vietnamese, false) => {
            format!("Đã đăng nhập qua máy chủ dự phòng với tên {username}")
        }
        (Language::Chinese, true) => format!("已通过 Motly Auth（motlysuana.org）登录：{username}"),
        (Language::Chinese, false) => format!("已通过备用 OAuth 服务器登录：{username}"),
    }
}

pub fn playback_failed_toast(lang: Language, err: &str) -> String {
    match lang {
        Language::English => format!("Playback failed: {err}"),
        Language::Vietnamese => format!("Phát nhạc thất bại: {err}"),
        Language::Chinese => format!("播放失败：{err}"),
    }
}

pub fn added_to_queue_toast(lang: Language, title: &str) -> String {
    match lang {
        Language::English => format!("Added '{title}' to queue"),
        Language::Vietnamese => format!("Đã thêm '{title}' vào hàng đợi"),
        Language::Chinese => format!("已将“{title}”加入播放队列"),
    }
}

pub fn audio_output_toast(lang: Language, device: &str) -> String {
    match lang {
        Language::English => format!("Audio output: {device}"),
        Language::Vietnamese => format!("Đầu ra âm thanh: {device}"),
        Language::Chinese => format!("音频输出：{device}"),
    }
}

pub fn cleared_cache_toast(lang: Language, count: usize) -> String {
    match lang {
        Language::English => format!("Cleared {count} cached audio files"),
        Language::Vietnamese => format!("Đã xóa {count} tệp nhạc đệm"),
        Language::Chinese => format!("已清除 {count} 个音频缓存文件"),
    }
}

// ── [discover] SoundCloud signature experience (Home, Radio, Resolve, Waveform) ──

pub struct DiscoverStrings {
    pub nav_home: &'static str,
    pub home_title: &'static str,
    pub home_stream_tab: &'static str,
    pub home_charts_tab: &'static str,
    pub home_refresh_tip: &'static str,
    pub stream_signin_title: &'static str,
    pub stream_signin_sub: &'static str,
    pub stream_token_title: &'static str,
    pub stream_token_sub: &'static str,
    pub stream_empty_title: &'static str,
    pub stream_empty_sub: &'static str,
    pub browse_trending_btn: &'static str,
    pub chart_kind_trending: &'static str,
    pub chart_kind_newest: &'static str,
    pub genre_all: &'static str,
    pub charts_empty_title: &'static str,
    pub charts_empty_sub: &'static str,
    pub search_tab_playlists: &'static str,
    pub search_playlists_label: &'static str,
    pub search_playlists_empty_title: &'static str,
    pub search_playlists_empty_sub: &'static str,
    pub toast_radio_continue: &'static str,
    pub toast_radio_none: &'static str,
    pub autoplay_card_title: &'static str,
    pub autoplay_card_sub: &'static str,
    pub autoplay_title: &'static str,
    pub autoplay_sub: &'static str,
    // [smart-radio]
    pub smart_hero_title: &'static str,
    pub smart_hero_badge: &'static str,
    pub start_smart_mix_btn: &'static str,
    pub building_smart_mix_btn: &'static str,
    pub smart_radio_title: &'static str,
    pub smart_radio_sub: &'static str,
    pub reset_taste_btn: &'static str,
    pub toast_taste_reset: &'static str,
    pub toast_smart_radio_continue: &'static str,
}

static ENGLISH_DISCOVER: DiscoverStrings = DiscoverStrings {
    nav_home: "Home",
    home_title: "Home",
    home_stream_tab: "Your Stream",
    home_charts_tab: "Charts",
    home_refresh_tip: "Refresh",
    stream_signin_title: "Sign in to see your Stream",
    stream_signin_sub: "New uploads and reposts from artists you follow show up here.",
    stream_token_title: "Your Stream needs a direct SoundCloud token",
    stream_token_sub: "Browser Allow sessions can't read the feed. Use cookie import or paste an oauth_token in Settings.",
    stream_empty_title: "Your Stream is empty",
    stream_empty_sub: "Follow some artists to fill your feed with new tracks.",
    browse_trending_btn: "Browse Charts",
    chart_kind_trending: "Trending",
    chart_kind_newest: "Newest",
    genre_all: "All music",
    charts_empty_title: "Nothing here right now",
    charts_empty_sub: "Try another genre or refresh in a moment.",
    search_tab_playlists: "Playlists & Albums",
    search_playlists_label: "Playlists & Albums",
    search_playlists_empty_title: "Search playlists & albums",
    search_playlists_empty_sub: "Type a name, or paste a soundcloud.com link to open it directly.",
    toast_radio_continue: "Autoplay: continuing with related tracks",
    toast_radio_none: "Autoplay: no related tracks found",
    autoplay_card_title: "Playback",
    autoplay_card_sub: "SoundCloud-style continuous listening.",
    autoplay_title: "Autoplay Radio",
    autoplay_sub: "When the queue ends, keep playing related tracks.",
    // [smart-radio]
    smart_hero_title: "Smart Radio For You",
    smart_hero_badge: "HYBRID 80/20",
    start_smart_mix_btn: "Start Smart Mix",
    building_smart_mix_btn: "Building Mix...",
    smart_radio_title: "Smart Taste Ranking (Spotify-style)",
    smart_radio_sub: "Multi-seed fan-out, co-occurrence boost, <20s skip penalty, duration coherence, and 80/20 discovery.",
    reset_taste_btn: "Reset Taste Profile",
    toast_taste_reset: "Taste profile reset",
    toast_smart_radio_continue: "Smart Radio: continuing with personalized tracks",
};

static VIETNAMESE_DISCOVER: DiscoverStrings = DiscoverStrings {
    nav_home: "Trang chủ",
    home_title: "Trang chủ",
    home_stream_tab: "Bảng tin",
    home_charts_tab: "Bảng xếp hạng",
    home_refresh_tip: "Làm mới",
    stream_signin_title: "Đăng nhập để xem Bảng tin",
    stream_signin_sub: "Bài mới và repost từ các nghệ sĩ bạn theo dõi sẽ hiện ở đây.",
    stream_token_title: "Bảng tin cần token SoundCloud trực tiếp",
    stream_token_sub: "Phiên Browser Allow không đọc được bảng tin. Hãy nhập cookie hoặc dán oauth_token trong Cài đặt.",
    stream_empty_title: "Bảng tin đang trống",
    stream_empty_sub: "Hãy theo dõi vài nghệ sĩ để nhận bài hát mới.",
    browse_trending_btn: "Xem Bảng xếp hạng",
    chart_kind_trending: "Thịnh hành",
    chart_kind_newest: "Mới nhất",
    genre_all: "Tất cả",
    charts_empty_title: "Chưa có gì ở đây",
    charts_empty_sub: "Hãy thử thể loại khác hoặc làm mới sau ít phút.",
    search_tab_playlists: "Playlist & Album",
    search_playlists_label: "Playlist & Album",
    search_playlists_empty_title: "Tìm playlist & album",
    search_playlists_empty_sub: "Nhập tên, hoặc dán liên kết soundcloud.com để mở trực tiếp.",
    toast_radio_continue: "Tự động phát: tiếp tục với các bài liên quan",
    toast_radio_none: "Tự động phát: không tìm thấy bài liên quan",
    autoplay_card_title: "Phát nhạc",
    autoplay_card_sub: "Nghe liên tục theo phong cách SoundCloud.",
    autoplay_title: "Tự động phát (Radio)",
    autoplay_sub: "Khi hết hàng đợi, tự động phát tiếp các bài liên quan.",
    // [smart-radio]
    smart_hero_title: "Đài phát Thông minh cho bạn",
    smart_hero_badge: "PHỐI 80/20",
    start_smart_mix_btn: "Phát Smart Mix",
    building_smart_mix_btn: "Đang tạo Mix...",
    smart_radio_title: "Xếp hạng Thông minh theo Gu (kiểu Spotify)",
    smart_radio_sub: "Phối đa hạt giống, ưu tiên đồng xuất hiện, phạt lướt nhanh <20s, đồng bộ thời lượng và 80/20 khám phá.",
    reset_taste_btn: "Đặt lại Hồ sơ Gu nhạc",
    toast_taste_reset: "Đã đặt lại hồ sơ gu nhạc",
    toast_smart_radio_continue: "Đài phát Thông minh: tiếp tục với các bài hợp gu",
};

static CHINESE_DISCOVER: DiscoverStrings = DiscoverStrings {
    nav_home: "首页",
    home_title: "首页",
    home_stream_tab: "动态",
    home_charts_tab: "排行榜",
    home_refresh_tip: "刷新",
    stream_signin_title: "登录后查看你的动态",
    stream_signin_sub: "你关注的艺人发布的新作品和转发内容会显示在这里。",
    stream_token_title: "查看动态需要 SoundCloud 直接 Token",
    stream_token_sub: "浏览器 Allow 授权会话无法读取动态。请导入 Cookie，或在设置中粘贴 oauth_token。",
    stream_empty_title: "动态列表为空",
    stream_empty_sub: "关注一些艺人，即可在这里查看他们的新作品。",
    browse_trending_btn: "浏览排行榜",
    chart_kind_trending: "热门趋势",
    chart_kind_newest: "最新发布",
    genre_all: "全部音乐",
    charts_empty_title: "目前没有内容",
    charts_empty_sub: "请尝试其他音乐流派，或稍后刷新。",
    search_tab_playlists: "播放列表与专辑",
    search_playlists_label: "播放列表与专辑",
    search_playlists_empty_title: "搜索播放列表与专辑",
    search_playlists_empty_sub: "输入名称，或粘贴 soundcloud.com 链接直接打开。",
    toast_radio_continue: "自动播放：正在继续播放相关歌曲",
    toast_radio_none: "自动播放：未找到相关歌曲",
    autoplay_card_title: "播放",
    autoplay_card_sub: "SoundCloud 风格的连续聆听体验。",
    autoplay_title: "自动电台",
    autoplay_sub: "播放队列结束后，继续播放相关歌曲。",
    smart_hero_title: "为你推荐的智能电台",
    smart_hero_badge: "混合推荐 80/20",
    start_smart_mix_btn: "开始智能混播",
    building_smart_mix_btn: "正在生成混播列表……",
    smart_radio_title: "智能口味排序（类似 Spotify）",
    smart_radio_sub: "多种种子扩展、共同出现加权、跳过不足 20 秒的惩罚、时长协调，以及 80/20 的探索推荐。",
    reset_taste_btn: "重置音乐偏好",
    toast_taste_reset: "已重置音乐偏好",
    toast_smart_radio_continue: "智能电台：正在继续播放符合你偏好的歌曲",
};

pub const fn dtr(lang: Language) -> &'static DiscoverStrings {
    match lang {
        Language::English => &ENGLISH_DISCOVER,
        Language::Vietnamese => &VIETNAMESE_DISCOVER,
        Language::Chinese => &CHINESE_DISCOVER,
    }
}

/// Translates known SoundCloud connection failures while keeping the URL and
/// transport detail visible so users can still diagnose DNS, proxy and TLS issues.
pub fn localize_api_error(lang: Language, raw: &str) -> String {
    if lang != Language::Chinese {
        return raw.to_string();
    }

    if let Some(detail) = raw.strip_prefix("Failed to reach soundcloud.com:") {
        let detail = detail.trim().replace(
            "error sending request for url",
            "网络请求发送失败，目标地址",
        );
        return format!(
            "无法连接到音乐服务 SoundCloud（soundcloud.com）：{detail}。请检查网络连接、DNS、代理或防火墙设置。"
        );
    }

    if let Some(detail) = raw.strip_prefix("Failed to read soundcloud.com body:") {
        return format!(
            "已连接到 SoundCloud（soundcloud.com），但读取响应内容失败：{}。请检查网络状况或稍后重试。",
            detail.trim()
        );
    }

    raw.to_string()
}

pub fn resolve_failed_toast(lang: Language, err: &str) -> String {
    match lang {
        Language::English => format!("Couldn't open SoundCloud link: {err}"),
        Language::Vietnamese => format!("Không mở được liên kết SoundCloud: {err}"),
        Language::Chinese => format!("无法打开 SoundCloud 链接：{err}"),
    }
}

pub fn playing_from_link_toast(lang: Language, title: &str) -> String {
    match lang {
        Language::English => format!("Playing from link: {title}"),
        Language::Vietnamese => format!("Đang phát từ liên kết: {title}"),
        Language::Chinese => format!("正在播放链接中的内容：{title}"),
    }
}

// [audio]
pub fn crossfade_label(lang: Language, secs: f32) -> String {
    if secs < 0.05 {
        match lang {
            Language::English => "Crossfade: 0.0 s (Sample-Accurate Gapless)".to_string(),
            Language::Vietnamese => "Crossfade: 0.0 giây (Phát liền mạch Gapless)".to_string(),
            Language::Chinese => "淡入淡出：0.0 秒（无缝播放）".to_string(),
        }
    } else {
        match lang {
            Language::English => format!("Crossfade: {secs:.1} s"),
            Language::Vietnamese => format!("Crossfade: {secs:.1} giây"),
            Language::Chinese => format!("淡入淡出：{secs:.1} 秒"),
        }
    }
}

pub fn sleep_preset_min_label(lang: Language, mins: u32) -> String {
    match lang {
        Language::English => format!("{mins}m"),
        Language::Vietnamese => format!("{mins}p"),
        Language::Chinese => format!("{mins} 分钟"),
    }
}

pub fn sleep_countdown_short(lang: Language, remaining_secs: Option<f64>, end_of_track: bool) -> String {
    if let Some(rem) = remaining_secs.filter(|r| r.is_finite()) {
        let total = rem.ceil().max(0.0) as u64;
        let mins = total / 60;
        let secs = total % 60;
        format!("{mins}:{secs:02}")
    } else if end_of_track {
        tr(lang).sleep_eot_short.to_string()
    } else {
        "--:--".to_string()
    }
}

pub fn sleep_status_banner(lang: Language, remaining_secs: Option<f64>, end_of_track: bool) -> String {
    let cd = sleep_countdown_short(lang, remaining_secs, end_of_track);
    match (lang, end_of_track && remaining_secs.is_none()) {
        (Language::English, true) => "Active · Pauses at end of current track".to_string(),
        (Language::Vietnamese, true) => "Đang bật · Tạm dừng khi hết bài hiện tại".to_string(),
        (Language::English, false) => format!("Active · Pauses in {cd}"),
        (Language::Vietnamese, false) => format!("Đang bật · Tạm dừng sau {cd}"),
        (Language::Chinese, true) => "已启用 · 当前歌曲结束时暂停".to_string(),
        (Language::Chinese, false) => format!("已启用 · 将在 {cd} 后暂停"),
    }
}

// [smart-crossfade]
pub fn smart_crossfade_label(lang: Language, secs: f32, smart: bool) -> String {
    if !smart {
        return crossfade_label(lang, secs);
    }
    if secs < 0.05 {
        match lang {
            Language::English => "Crossfade: 0.0 s (Smart Gapless · Auto Silence Trim)".to_string(),
            Language::Vietnamese => {
                "Crossfade: 0.0 giây (Gapless thông minh · Tự cắt khoảng lặng)".to_string()
            }
            Language::Chinese => "淡入淡出：0.0 秒（智能无缝播放 · 自动裁剪静音）".to_string(),
        }
    } else {
        match lang {
            Language::English => format!("Crossfade: {secs:.1} s (Smart · Bass Swap)"),
            Language::Vietnamese => format!("Crossfade: {secs:.1} giây (Thông minh · Đảo Bass)"),
            Language::Chinese => format!("淡入淡出：{secs:.1} 秒（智能 · 低音交替）"),
        }
    }
}

// [native-adblock]
pub fn adblock_shield_badge(lang: Language, blocked: u64) -> String {
    match lang {
        Language::English => format!("Pure Native Rust · 0 WebView · Blocked: {blocked}"),
        Language::Vietnamese => format!("Pure Native Rust · 0 WebView · Đã chặn: {blocked}"),
        Language::Chinese => format!("纯原生 Rust · 0 WebView · 已拦截：{blocked}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_language_is_chinese_and_all_variants_have_distinct_translations() {
        assert_eq!(Language::default(), Language::Chinese);
        let en = tr(Language::English);
        let vi = tr(Language::Vietnamese);
        let zh = tr(Language::Chinese);

        assert_ne!(en.settings_title, vi.settings_title);
        assert_ne!(en.settings_title, zh.settings_title);
        assert_ne!(en.account_card_title, zh.account_card_title);
        assert_ne!(en.nav_search, zh.nav_search);
        assert!(!en.chromium_desc.is_empty());
        assert!(!vi.chromium_desc.is_empty());
        assert!(!zh.chromium_desc.is_empty());
        assert!(en.gateway_hint.contains("motlysuana.org"));
        assert!(vi.gateway_hint.contains("motlysuana.org"));
        assert!(zh.gateway_hint.contains("motlysuana.org"));
    }

    #[test]
    fn formatted_helpers_render_clean_english_vietnamese_and_chinese() {
        assert_eq!(tracks_count(Language::English, 5), "5 tracks");
        assert_eq!(tracks_count(Language::Vietnamese, 5), "5 bài hát");
        assert_eq!(tracks_count(Language::Chinese, 5), "5 首歌曲");
        assert_eq!(eq_preset_label(Language::Chinese, "Bass Boost"), "低音增强");
        assert_eq!(
            eq_preset_label(Language::Vietnamese, "Bass Boost"),
            "Tăng Bass"
        );
        assert!(signed_in_oauth_toast(Language::Vietnamese, "Minh", true).contains("motlysuana.org"));
        assert!(crossfade_label(Language::English, 0.0).contains("Gapless"));
        assert!(crossfade_label(Language::Vietnamese, 4.0).contains("4.0"));
        assert_eq!(sleep_preset_min_label(Language::English, 15), "15m");
        assert_eq!(sleep_preset_min_label(Language::Vietnamese, 15), "15p");
        assert_eq!(sleep_preset_min_label(Language::Chinese, 15), "15 分钟");
        assert_eq!(sleep_countdown_short(Language::English, Some(90.0), false), "1:30");
    }

    // [smart-crossfade]
    #[test]
    fn smart_crossfade_strings_and_labels_are_trilingual() {
        let en = tr(Language::English);
        let vi = tr(Language::Vietnamese);
        let zh = tr(Language::Chinese);
        assert_ne!(en.smart_crossfade_title, vi.smart_crossfade_title);
        assert_ne!(en.smart_crossfade_title, zh.smart_crossfade_title);
        assert_ne!(en.smart_crossfade_sub, vi.smart_crossfade_sub);
        assert_ne!(en.xf_chip_off, vi.xf_chip_off);
        assert_ne!(en.xf_chip_auto_smart, vi.xf_chip_auto_smart);
        assert!(smart_crossfade_label(Language::English, 5.0, true).contains("Bass Swap"));
        assert!(smart_crossfade_label(Language::Vietnamese, 5.0, true).contains("Đảo Bass"));
        assert!(smart_crossfade_label(Language::Chinese, 5.0, true).contains("低音交替"));
        assert_eq!(
            smart_crossfade_label(Language::English, 3.0, false),
            crossfade_label(Language::English, 3.0)
        );
    }

    // [opt-07]
    #[test]
    fn low_spec_strings_are_trilingual() {
        let en = tr(Language::English);
        let vi = tr(Language::Vietnamese);
        let zh = tr(Language::Chinese);
        assert_eq!(en.low_spec_title, "Low-Spec / Potato PC Mode");
        assert_eq!(vi.low_spec_title, "Chế độ Máy yếu (Siêu mượt)");
        assert!(!en.low_spec_sub.is_empty());
        assert!(!vi.low_spec_sub.is_empty());
        assert_ne!(en.low_spec_sub, vi.low_spec_sub);
        assert_eq!(zh.low_spec_title, "低配置电脑模式");
        assert!(!zh.low_spec_sub.is_empty());
    }

    // [ytm-search]
    #[test]
    fn ytm_search_strings_are_trilingual_and_mention_links() {
        let en = tr(Language::English);
        let vi = tr(Language::Vietnamese);
        let zh = tr(Language::Chinese);
        assert!(en.search_placeholder_links.contains("Spotify"));
        assert!(en.search_placeholder_links.contains("YouTube"));
        assert!(en.search_placeholder_links.contains("SoundCloud"));
        assert!(vi.search_placeholder_links.contains("Spotify"));
        assert_ne!(en.search_source_ytm, vi.search_source_ytm);
        assert_ne!(en.search_empty_title_ytm, vi.search_empty_title_ytm);
        assert_ne!(en.search_empty_title_ytm, zh.search_empty_title_ytm);
        assert_eq!(zh.search_tab_tracks, "歌曲");
        assert_eq!(zh.search_tab_users, "艺人与用户");
        assert_eq!(dtr(Language::Chinese).search_tab_playlists, "播放列表与专辑");
        assert_eq!(zh.search_source_ytm, "YouTube Music（官方）");
        assert_eq!(zh.search_source_sc, "SoundCloud 曲库");
    }

    #[test]
    fn soundcloud_connection_error_is_chinese_and_keeps_target_url() {
        let raw = "Failed to reach soundcloud.com: error sending request for url (https://soundcloud.com/)";
        let translated = localize_api_error(Language::Chinese, raw);
        assert!(translated.contains("无法连接到音乐服务 SoundCloud"));
        assert!(translated.contains("https://soundcloud.com/"));
        assert!(translated.contains("网络请求发送失败"));
        assert!(!translated.contains("Failed to reach soundcloud.com"));
        assert_eq!(localize_api_error(Language::English, raw), raw);
    }

    // [native-adblock]
    #[test]
    fn native_adblock_strings_and_badge_are_trilingual() {
        let en = tr(Language::English);
        let vi = tr(Language::Vietnamese);
        let zh = tr(Language::Chinese);
        assert_ne!(en.adblock_card_title, vi.adblock_card_title);
        assert_ne!(en.adblock_toggle_title, vi.adblock_toggle_title);
        assert_ne!(en.hide_previews_title, vi.hide_previews_title);
        assert_ne!(en.hide_previews_title, zh.hide_previews_title);
        assert_eq!(
            adblock_shield_badge(Language::English, 7),
            "Pure Native Rust · 0 WebView · Blocked: 7"
        );
        assert!(adblock_shield_badge(Language::Vietnamese, 7).contains("Đã chặn: 7"));
        assert!(adblock_shield_badge(Language::Chinese, 7).contains("已拦截：7"));
    }
}
