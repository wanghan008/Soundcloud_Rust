//! Seamless `ytm-rs`-style main content stage:
//! - Frameless integrated top bar (centered/left search pill + single compact Account avatar
//!   button, respecting the top-right custom window controls).
//! - Clean edge-to-edge Search, Liked Tracks, Playlists (grid + detail hero), Queue,
//!   and Settings pages — and hides the search bar completely when Now Playing is open.

use std::sync::Arc;

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Margin, Rect, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, Vec2,
};

use crate::artwork::ArtworkCache;
use crate::audio::SleepStatus; // [audio]
use crate::config::AppConfig;
use crate::i18n::{tracks_count, tr, Language};
use crate::models::{
    LoginBrowserTab, NavTab, NowPlayingPane, Playlist, ProfileTab, SearchMode, SearchSource,
    SettingsTab, StreamQuality, Track, User, UserProfile,
};
use crate::ui::icons::{paint_lucide, LUCIDE_REFRESH, LUCIDE_SEARCH, LUCIDE_USER, LUCIDE_X};
use crate::ui::lyrics_view::LyricsViewState; // [audio]
use crate::ui::now_playing::{render_now_playing, NowPlayingAction, NowPlayingProps};
use crate::ui::profile_view::{
    render_profile_view, user_card, ProfileViewAction, ProfileViewProps,
};
use crate::ui::settings_view::{render_settings_view, SettingsAction, SettingsViewProps};
use crate::ui::theme::{
    anim_bool, bold, ease_out_cubic, glass, lerp_color, regular, semibold, with_alpha, ERROR_RED,
    GREEN_GO, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::titlebar::{drag_area, right_controls_width, TITLEBAR_HEIGHT};
use crate::ui::widgets::{
    chip_toggle, empty_state, paint_liquid_glass_panel, paint_spinner, pill_button,
    playlist_card, render_playlist_detail, track_row, virtual_rows_begin, virtual_rows_end,
};

pub struct MainViewProps<'a> {
    pub active_tab: NavTab,
    pub settings_tab: &'a mut SettingsTab,
    pub browser_tab: &'a mut LoginBrowserTab,
    pub show_token: &'a mut bool,
    pub now_playing_open: bool,
    pub config: &'a mut AppConfig,
    pub artwork: &'a mut ArtworkCache,
    pub user: Option<&'a User>,
    pub token_input: &'a mut String,
    pub auth_busy: bool,
    pub auth_error: Option<&'a str>,
    pub oauth_waiting_url: Option<&'a str>,
    pub oauth_waiting_host: Option<&'a str>,
    pub has_session_auth: bool,
    pub output_devices: &'a [String],
    pub cache_bytes: u64,
    pub cache_tracks: usize,
    pub cfg_path: &'a str,
    pub cache_path: &'a str,
    pub crash_log_path: &'a str,
    pub current_track: Option<&'a Track>,
    pub current_quality: Option<StreamQuality>,
    pub is_playing: bool,
    pub search_query: &'a mut String,
    pub search_mode: &'a mut SearchMode,
    pub search_results: &'a [Track],
    pub search_has_more: bool,
    pub search_users: &'a [UserProfile],
    pub search_users_has_more: bool,
    pub search_busy: bool,
    pub search_error: Option<&'a str>,
    pub profile_view_open: bool,
    pub active_profile: Option<&'a UserProfile>,
    pub profile_tab: &'a mut ProfileTab,
    pub profile_popular: &'a [Track],
    pub profile_tracks: &'a [Track],
    pub profile_tracks_has_more: bool,
    pub profile_tracks_busy: bool,
    pub profile_playlists: &'a [Playlist],
    pub profile_selected_playlist: Option<&'a Playlist>,
    pub profile_likes: &'a [Track],
    pub profile_likes_has_more: bool,
    pub profile_likes_busy: bool,
    pub profile_busy: bool,
    pub profile_follow_busy: bool,
    pub profile_error: Option<&'a str>,
    pub likes_tracks: &'a [Track],
    pub likes_filter: &'a mut String,
    pub likes_has_more: bool,
    pub likes_busy: bool,
    pub likes_error: Option<&'a str>,
    pub playlists: &'a [Playlist],
    pub selected_playlist: Option<&'a Playlist>,
    pub playlists_busy: bool,
    pub playlists_error: Option<&'a str>,
    pub queue: &'a [Track],
    pub queue_index: Option<usize>,
    pub accent: Color32,
    pub dominant_tint: Color32,
    pub now_playing_t: f32,
    pub sidebar_hidden: bool,
    pub time: f64,
    pub frameless: bool,
    /// [discover] Home / Playlists search / waveform state.
    pub discover: &'a mut crate::ui::discover::DiscoverState,
    // [library]
    pub library: &'a mut crate::library::LibraryState,
    // [audio]
    pub np_pane: &'a mut NowPlayingPane,
    pub lyrics: &'a LyricsViewState,
    pub position_secs: f64,
    pub sleep_status: Option<SleepStatus>,
    pub network_test_busy: bool,
    pub network_test_result: Option<&'a str>,
}

#[derive(Default)]
pub struct MainViewAction {
    pub submit_search: Option<String>,
    pub search_mode_changed: bool,
    pub load_more_search: bool,
    pub play_track_in_list: Option<(usize, Vec<Track>)>,
    pub play_shuffled_list: Option<Vec<Track>>,
    pub play_queue_index: Option<usize>,
    pub remove_queue_index: Option<usize>,
    pub shuffle_queue: bool,
    pub clear_queue: bool,
    pub enqueue_track: Option<Track>,
    pub toggle_like: Option<(u64, bool)>,
    pub load_more_likes: bool,
    pub refresh_likes: bool,
    pub open_playlist: Option<u64>,
    pub play_playlist: Option<u64>,
    pub close_playlist: bool,
    pub refresh_playlists: bool,
    pub open_account_settings: bool,
    pub start_browser_oauth: bool,
    pub open_artist: Option<u64>,
    pub profile: ProfileViewAction,
    pub now_playing: NowPlayingAction,
    pub settings: SettingsAction,
    pub discover: crate::ui::discover::DiscoverAction, // [discover]
    // [ytm-search]
    pub search_source_changed: bool,
    pub play_single_search_track: Option<Track>,
}

pub fn render_main_view(ctx: &egui::Context, props: MainViewProps<'_>) -> MainViewAction {
    let mut action = MainViewAction::default();

    let frame = egui::Frame::NONE
        .fill(Color32::TRANSPARENT)
        .inner_margin(Margin {
            left: if props.sidebar_hidden { 10 } else { 5 },
            right: 10,
            top: 10,
            bottom: 6,
        });

    egui::CentralPanel::default()
        .frame(frame)
        .show(ctx, |ui| {
            let stage = ui.max_rect();
            let base_alpha = if props.now_playing_open { 196 } else { 178 };
            paint_liquid_glass_panel(
                ui.painter(),
                stage,
                18,
                base_alpha,
                props.dominant_tint,
                true,
            );
            ui.set_clip_rect(stage.shrink(1.5));

            // Smooth animated slide-up Now Playing sheet (260ms cubic ease-out)
            if props.now_playing_open || props.now_playing_t > 0.35 {
                let np_rect = stage.shrink2(vec2(4.0, 2.0));
                let mut np_ui = ui.new_child(egui::UiBuilder::new().max_rect(np_rect));
                action.now_playing = render_now_playing(
                    &mut np_ui,
                    NowPlayingProps {
                        artwork: props.artwork,
                        current_track: props.current_track,
                        current_quality: props.current_quality,
                        is_playing: props.is_playing,
                        queue: props.queue,
                        queue_index: props.queue_index,
                        compact_rows: props.config.compact_rows,
                        accent: props.accent,
                        time: props.time,
                        slide_t: props.now_playing_t,
                        frameless: props.frameless,
                        lang: props.config.language,
                        discover: &mut *props.discover, // [discover]
                        // [audio]
                        pane: props.np_pane,
                        lyrics: props.lyrics,
                        position_secs: props.position_secs,
                        sleep_status: props.sleep_status,
                    },
                );
                return;
            }

            // Frameless top drag strip across the top of the rounded stage
            drag_area(
                ui,
                Rect::from_min_size(stage.min, vec2(stage.width(), TITLEBAR_HEIGHT)),
                "main_top",
                props.frameless,
            );

            // ── Top Bar: Floating Glass Search Pill + Account Avatar ─────────
            let right_win_w = right_controls_width(props.frameless);
            let top_rect = Rect::from_min_size(
                pos2(stage.left() + 20.0, stage.top() + 12.0),
                vec2((stage.width() - 40.0 - right_win_w).max(200.0), 38.0),
            );
            render_top_bar(
                ui,
                top_rect,
                props.search_query,
                *props.search_mode,
                props.search_busy,
                props.user,
                props.accent,
                props.time,
                props.config.language,
                &mut action,
            );

            // ── Smooth Page-Enter Slide Transition on Tab / Playlist / Profile Change
            let page_key = (
                if props.profile_view_open {
                    250u8
                } else {
                    props.active_tab as u8
                },
                if props.profile_view_open {
                    props
                        .profile_selected_playlist
                        .map(|p| p.id)
                        .or_else(|| props.active_profile.map(|p| p.id))
                } else {
                    props.selected_playlist.map(|p| p.id)
                },
                if props.profile_view_open {
                    *props.profile_tab as u8
                } else if props.active_tab == NavTab::History {
                    u8::from(props.library.history_offline_tab)
                } else {
                    *props.settings_tab as u8
                },
            );
            let slide_y = {
                let key_id = Id::new("motly_page_key");
                let time_id = Id::new("motly_page_t0");
                let changed = ctx.data_mut(|d| {
                    let prev = d.get_temp::<(u8, Option<u64>, u8)>(key_id);
                    if prev != Some(page_key) {
                        d.insert_temp(key_id, page_key);
                        d.insert_temp(time_id, props.time);
                        true
                    } else {
                        false
                    }
                });
                let t0 = ctx.data(|d| d.get_temp::<f64>(time_id).unwrap_or(props.time - 1.0));
                let elapsed = ((props.time - t0) / 0.18).clamp(0.0, 1.0) as f32;
                let eased = ease_out_cubic(if changed { 0.0 } else { elapsed });
                (1.0 - eased) * 11.0
            };

            // ── Main Scrollable Page Body ────────────────────────────────────
            let body_rect = Rect::from_min_max(
                pos2(stage.left() + 22.0, top_rect.bottom() + 10.0 + slide_y),
                pos2(stage.right() - 18.0, stage.bottom() - 8.0),
            );
            let mut body = ui.new_child(egui::UiBuilder::new().max_rect(body_rect));
            let current_id = props.current_track.map(|t| t.id);
            let compact = props.config.compact_rows;
            let lang = props.config.language;

            if props.profile_view_open {
                action.profile = render_profile_view(
                    &mut body,
                    ProfileViewProps {
                        profile: props.active_profile,
                        loading: props.profile_busy,
                        error: props.profile_error,
                        active_tab: props.profile_tab,
                        popular: props.profile_popular,
                        tracks: props.profile_tracks,
                        tracks_has_more: props.profile_tracks_has_more,
                        tracks_busy: props.profile_tracks_busy,
                        playlists: props.profile_playlists,
                        selected_playlist: props.profile_selected_playlist,
                        playlists_busy: props.profile_busy,
                        likes: props.profile_likes,
                        likes_has_more: props.profile_likes_has_more,
                        likes_busy: props.profile_likes_busy,
                        current_user_id: props.user.map(|u| u.id),
                        follow_busy: props.profile_follow_busy,
                        current_track_id: current_id,
                        is_playing: props.is_playing,
                        compact_rows: compact,
                        artwork: props.artwork,
                        accent: props.accent,
                        time: props.time,
                        lang,
                    },
                );
            } else {
                match props.active_tab {
                    // [discover] Home tab + Playlists & Albums search / opened playlist detail
                    NavTab::Home => crate::ui::home_view::render_home_tab(
                        &mut body,
                        crate::ui::home_view::HomeViewProps {
                            state: &mut *props.discover,
                            signed_in: props.user.is_some(),
                            can_stream: props.user.is_some() && props.config.oauth_token.is_some(),
                            current_id,
                            is_playing: props.is_playing,
                            compact,
                            artwork: props.artwork,
                            accent: props.accent,
                            time: props.time,
                            lang,
                        },
                        &mut action,
                    ),
                    NavTab::Search
                        if crate::ui::home_view::search_override_active(
                            props.discover,
                            *props.search_mode,
                        ) =>
                    {
                        crate::ui::home_view::render_search_discover(
                            &mut body,
                            crate::ui::home_view::SearchDiscoverProps {
                                state: &*props.discover,
                                mode: props.search_mode,
                                source: &mut props.config.search_source, // [ytm-search]
                                busy: props.search_busy,
                                error: props.search_error,
                                current_id,
                                is_playing: props.is_playing,
                                compact,
                                artwork: props.artwork,
                                accent: props.accent,
                                time: props.time,
                                lang,
                            },
                            &mut action,
                        )
                    }
                    NavTab::Search => render_search_tab(
                        &mut body,
                        props.search_mode,
                        &mut props.config.search_source,
                        props.search_results,
                        props.search_has_more,
                        props.search_users,
                        props.search_users_has_more,
                        props.search_busy,
                        props.search_error,
                        current_id,
                        props.is_playing,
                        compact,
                        props.artwork,
                        props.accent,
                        props.time,
                        lang,
                        &mut action,
                    ),
                    NavTab::Likes => render_likes_tab(
                        &mut body,
                        props.user,
                        props.likes_tracks,
                        props.likes_filter,
                        props.likes_has_more,
                        props.likes_busy,
                        props.likes_error,
                        current_id,
                        props.is_playing,
                        compact,
                        props.artwork,
                        props.accent,
                        props.time,
                        lang,
                        &mut action,
                    ),
                    NavTab::Playlists => render_playlists_tab(
                        &mut body,
                        props.user,
                        props.playlists,
                        props.selected_playlist,
                        props.playlists_busy,
                        props.playlists_error,
                        current_id,
                        props.is_playing,
                        compact,
                        props.artwork,
                        props.accent,
                        props.time,
                        lang,
                        &mut action,
                    ),
                    NavTab::Queue => render_queue_tab(
                        &mut body,
                        props.queue,
                        props.queue_index,
                        props.is_playing,
                        compact,
                        props.artwork,
                        props.accent,
                        props.time,
                        lang,
                        &mut action,
                    ),
                    NavTab::Settings => {
                        action.settings = render_settings_view(
                            &mut body,
                            SettingsViewProps {
                                active_tab: props.settings_tab,
                                browser_tab: props.browser_tab,
                                show_token: props.show_token,
                                config: props.config,
                                output_devices: props.output_devices,
                                cache_bytes: props.cache_bytes,
                                cache_tracks: props.cache_tracks,
                                user: props.user,
                                token_input: props.token_input,
                                auth_busy: props.auth_busy,
                                auth_error: props.auth_error,
                                oauth_waiting_url: props.oauth_waiting_url,
                                oauth_waiting_host: props.oauth_waiting_host,
                                has_session_auth: props.has_session_auth,
                                cfg_path: props.cfg_path,
                                cache_path: props.cache_path,
                                crash_log_path: props.crash_log_path,
                                accent: props.accent,
                                time: props.time,
                                // [audio]
                                sleep_status: props.sleep_status,
                                network_test_busy: props.network_test_busy,
                                network_test_result: props.network_test_result,
                            },
                        );
                    }
                    // [library]
                    NavTab::History => crate::ui::history_view::render_history_tab(
                        &mut body,
                        props.library,
                        current_id,
                        props.is_playing,
                        compact,
                        props.artwork,
                        props.accent,
                        props.time,
                        lang,
                    ),
                }
            }
        });

    action
}

#[allow(clippy::too_many_arguments)]
fn render_top_bar(
    ui: &mut Ui,
    rect: Rect,
    search_query: &mut String,
    search_mode: SearchMode,
    search_busy: bool,
    user: Option<&User>,
    accent: Color32,
    time: f64,
    lang: Language,
    action: &mut MainViewAction,
) {
    let s = tr(lang);
    let pill_w = (rect.width() - 56.0).clamp(180.0, 480.0);
    let pill_rect = Rect::from_min_size(rect.min, vec2(pill_w, 36.0));
    let pill_r = 18.0;

    let field_resp = ui
        .interact(pill_rect, Id::new("motly_search_pill"), Sense::click())
        .on_hover_cursor(CursorIcon::Text);

    let edit_id = Id::new("motly_search_input");
    let focused = ui.ctx().memory(|m| m.has_focus(edit_id));
    let fh = anim_bool(ui.ctx(), Id::new("motly_search_focus"), focused, 0.16);

    let well_fill = lerp_color(
        Color32::from_rgba_unmultiplied(8, 10, 16, 200),
        Color32::from_rgba_unmultiplied(12, 15, 24, 228),
        fh,
    );
    ui.painter()
        .rect_filled(pill_rect, CornerRadius::same(pill_r as u8), well_fill);
    ui.painter().rect_stroke(
        pill_rect,
        CornerRadius::same(pill_r as u8),
        Stroke::new(
            1.0_f32,
            lerp_color(glass(0.085), with_alpha(accent, 0.72), fh),
        ),
        StrokeKind::Inside,
    );

    paint_lucide(
        ui.ctx(),
        ui.painter(),
        LUCIDE_SEARCH,
        pos2(pill_rect.left() + 18.0, pill_rect.center().y),
        15.5,
        lerp_color(TEXT_MUTED, TEXT_PRIMARY, fh),
    );

    let clearable = !search_query.is_empty();
    let show_kbd_hint = !clearable && !focused && !search_busy && pill_rect.width() >= 280.0;
    let right_pad = if clearable || search_busy {
        34.0
    } else if show_kbd_hint {
        62.0
    } else {
        14.0
    };
    let text_rect = Rect::from_min_max(
        pos2(pill_rect.left() + 36.0, pill_rect.top() + 5.0),
        pos2(pill_rect.right() - right_pad, pill_rect.bottom() - 5.0),
    );
    let hint = if search_mode == SearchMode::Users {
        s.search_placeholder
    } else {
        s.search_placeholder_links
    };
    let edit = ui.put(
        text_rect,
        egui::TextEdit::singleline(search_query)
            .id(edit_id)
            .frame(false)
            .font(regular(13.5))
            .hint_text(
                egui::RichText::new(hint)
                    .font(regular(13.5))
                    .color(TEXT_MUTED),
            ),
    );

    if field_resp.clicked()
        || ui.input(|i| {
            i.modifiers.ctrl && (i.key_pressed(egui::Key::F) || i.key_pressed(egui::Key::K))
        })
    {
        edit.request_focus();
    }
    if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        let q = search_query.trim().to_string();
        if !q.is_empty() {
            action.submit_search = Some(q);
        }
    }

    if search_busy {
        paint_spinner(
            ui.painter(),
            pos2(pill_rect.right() - 18.0, pill_rect.center().y),
            6.5,
            time,
            accent,
        );
    } else if clearable {
        let xr = Rect::from_center_size(
            pos2(pill_rect.right() - 18.0, pill_rect.center().y),
            Vec2::splat(24.0),
        );
        let xresp = ui
            .interact(xr, Id::new("motly_search_clear"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(s.search_clear);
        if xresp.hovered() {
            ui.painter().circle_filled(xr.center(), 11.0, glass(0.12));
        }
        paint_lucide(
            ui.ctx(),
            ui.painter(),
            LUCIDE_X,
            xr.center(),
            13.0,
            TEXT_SECONDARY,
        );
        if xresp.clicked() {
            search_query.clear();
            edit.request_focus();
        }
    } else if search_query.is_empty() && !edit.has_focus() && pill_rect.width() >= 280.0 {
        let kbd_galley = ui
            .painter()
            .layout_no_wrap("Ctrl F".to_owned(), semibold(10.5), TEXT_MUTED);
        let kbd_size = kbd_galley.size() + vec2(12.0, 6.0);
        let kbd_rect = Rect::from_center_size(
            pos2(
                pill_rect.right() - 10.0 - kbd_size.x * 0.5,
                pill_rect.center().y,
            ),
            kbd_size,
        );
        ui.painter()
            .rect_filled(kbd_rect, CornerRadius::same(6), glass(0.05));
        ui.painter().rect_stroke(
            kbd_rect,
            CornerRadius::same(6),
            Stroke::new(1.0_f32, glass(0.085)),
            StrokeKind::Inside,
        );
        ui.painter().galley(
            kbd_rect.center() - kbd_galley.size() * 0.5,
            kbd_galley,
            TEXT_MUTED,
        );
    }

    // Single compact Account avatar circle on the right (identical to ytm-rs!)
    let av_center = pos2(rect.right() - 18.0, pill_rect.center().y);
    let av_rect = Rect::from_center_size(av_center, Vec2::splat(34.0));
    let tip = match user {
        Some(u) if u.is_go_plus => format!("{} (Go+) · {}", u.username, s.account_settings_suffix),
        Some(u) => format!("{} · {}", u.username, s.account_settings_suffix),
        None => s.account_signin_tip.to_string(),
    };
    let av_resp = ui
        .interact(av_rect, Id::new("motly_top_account"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip);
    let ah = anim_bool(ui.ctx(), av_resp.id.with("h"), av_resp.hovered(), 0.14);

    if let Some(u) = user {
        ui.painter().circle_filled(
            av_center,
            16.5,
            lerp_color(accent, Color32::BLACK, 0.32 - 0.10 * ah),
        );
        if u.is_go_plus {
            ui.painter().circle_stroke(
                av_center,
                17.5,
                Stroke::new(1.5_f32, with_alpha(GREEN_GO, 0.78)),
            );
        }
        let ch = u
            .username
            .chars()
            .next()
            .unwrap_or('S')
            .to_uppercase()
            .to_string();
        ui.painter()
            .text(av_center, Align2::CENTER_CENTER, ch, bold(14.0), Color32::WHITE);
    } else {
        ui.painter()
            .circle_filled(av_center, 16.5, glass(0.10 + 0.08 * ah));
        paint_lucide(
            ui.ctx(),
            ui.painter(),
            LUCIDE_USER,
            av_center,
            16.0,
            lerp_color(TEXT_SECONDARY, Color32::WHITE, ah),
        );
    }
    if av_resp.clicked() {
        action.open_account_settings = true;
    }
}

/// Lucide `sparkles` icon for the `YT Music (Official)` search source chip.
const LUCIDE_SPARKLES: &str =
    "M12 3l1.9 5.8a2 2 0 0 0 1.3 1.3L21 12l-5.8 1.9a2 2 0 0 0-1.3 1.3L12 21l-1.9-5.8a2 2 0 0 0-1.3-1.3L3 12l5.8-1.9a2 2 0 0 0 1.3-1.3L12 3zM5 3v4M3 5h4M19 17v4M17 19h4";
/// Lucide `cloud` icon for the `SoundCloud` search source chip.
const LUCIDE_CLOUD: &str = "M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z";

fn source_chip_toggle(
    ui: &mut Ui,
    icon_d: &'static str,
    label: &str,
    selected: bool,
    accent: Color32,
) -> egui::Response {
    let font = semibold(12.5);
    let fg = if selected { Color32::WHITE } else { TEXT_SECONDARY };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let icon_sz = 13.5_f32;
    let gap = 5.5_f32;
    let content_w = icon_sz + gap + galley.size().x;
    let size = vec2(content_w + 22.0, galley.size().y + 12.0);

    let (base_rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let h = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12));
    let s = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("s"), selected, 0.16));
    let sc = if resp.is_pointer_button_down_on() { 0.97 } else { 1.0 };
    let rect = Rect::from_center_size(base_rect.center(), base_rect.size() * sc);
    let r = (rect.height() * 0.5).round() as u8;

    let fill = lerp_color(
        glass(0.045 + 0.04 * h),
        with_alpha(accent, 0.18 + 0.04 * h),
        s,
    );
    let border = lerp_color(glass(0.075 + 0.04 * h), with_alpha(accent, 0.58), s);
    ui.painter().rect_filled(rect, CornerRadius::same(r), fill);
    ui.painter()
        .rect_stroke(rect, CornerRadius::same(r), Stroke::new(1.0_f32, border), StrokeKind::Inside);

    let text_col = lerp_color(lerp_color(TEXT_SECONDARY, TEXT_PRIMARY, h), Color32::WHITE, s);
    let icon_col = lerp_color(TEXT_SECONDARY, accent, s * 0.85 + h * 0.15);
    let start_x = rect.center().x - content_w * 0.5;
    paint_lucide(
        ui.ctx(),
        ui.painter(),
        icon_d,
        pos2(start_x + icon_sz * 0.5, rect.center().y),
        icon_sz,
        if selected { Color32::WHITE } else { icon_col },
    );
    ui.painter().galley(
        pos2(start_x + icon_sz + gap, rect.center().y - galley.size().y * 0.5),
        galley,
        text_col,
    );
    resp
}

/// Shared Search page mode + source selector bar (`Tracks | Artists & Users | Playlists & Albums`
/// alongside `YT Music (Official) | SoundCloud`).
pub(crate) fn render_search_header_chips(
    ui: &mut Ui,
    mode: &mut SearchMode,
    source: &mut SearchSource,
    accent: Color32,
    lang: Language,
    action: &mut MainViewAction,
) {
    let s = tr(lang);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        if chip_toggle(ui, s.search_tab_tracks, *mode == SearchMode::Tracks, accent).clicked()
            && *mode != SearchMode::Tracks
        {
            *mode = SearchMode::Tracks;
            action.search_mode_changed = true;
        }
        if chip_toggle(ui, s.search_tab_users, *mode == SearchMode::Users, accent).clicked()
            && *mode != SearchMode::Users
        {
            *mode = SearchMode::Users;
            action.search_mode_changed = true;
        }
        // [discover] Playlists & Albums search mode
        if chip_toggle(
            ui,
            crate::i18n::dtr(lang).search_tab_playlists,
            *mode == SearchMode::Playlists,
            accent,
        )
        .clicked()
            && *mode != SearchMode::Playlists
        {
            *mode = SearchMode::Playlists;
            action.search_mode_changed = true;
        }

        // [ytm-search] Subtle vertical glass divider + SearchSource selector chips
        let (sep_rect, _) = ui.allocate_exact_size(vec2(8.0, 24.0), Sense::hover());
        ui.painter().line_segment(
            [
                pos2(sep_rect.center().x, sep_rect.top() + 4.0),
                pos2(sep_rect.center().x, sep_rect.bottom() - 4.0),
            ],
            Stroke::new(1.0_f32, glass(0.14)),
        );

        if source_chip_toggle(
            ui,
            LUCIDE_SPARKLES,
            s.search_source_ytm,
            *source == SearchSource::YtMusic,
            accent,
        )
        .on_hover_text(s.search_source_ytm_tip)
        .clicked()
            && *source != SearchSource::YtMusic
        {
            *source = SearchSource::YtMusic;
            action.search_source_changed = true;
        }
        if source_chip_toggle(
            ui,
            LUCIDE_CLOUD,
            s.search_source_sc,
            *source == SearchSource::SoundCloud,
            accent,
        )
        .on_hover_text(s.search_source_sc_tip)
        .clicked()
            && *source != SearchSource::SoundCloud
        {
            *source = SearchSource::SoundCloud;
            action.search_source_changed = true;
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn render_search_tab(
    ui: &mut Ui,
    mode: &mut SearchMode,
    source: &mut SearchSource,
    results: &[Track],
    has_more: bool,
    user_results: &[UserProfile],
    user_has_more: bool,
    busy: bool,
    error: Option<&str>,
    current_id: Option<u64>,
    is_playing: bool,
    compact: bool,
    artwork: &mut ArtworkCache,
    accent: Color32,
    time: f64,
    lang: Language,
    action: &mut MainViewAction,
) {
    let s = tr(lang);
    render_search_header_chips(ui, mode, source, accent, lang, action);
    ui.add_space(10.0);

    if let Some(err) = error {
        ui.label(egui::RichText::new(err).font(regular(13.0)).color(ERROR_RED));
        ui.add_space(6.0);
    }

    if *mode == SearchMode::Users {
        if user_results.is_empty() {
            if busy {
                ui.add_space(48.0);
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                    paint_spinner(ui.painter(), r.center(), 11.0, time, accent);
                });
            } else {
                empty_state(
                    ui,
                    s.search_users_empty_title,
                    s.search_users_empty_sub,
                );
            }
            return;
        }

        ui.label(
            egui::RichText::new(format!("{}  ·  {}", s.search_users_label, user_results.len()))
                .font(bold(20.0))
                .color(TEXT_PRIMARY),
        );
        ui.add_space(10.0);

        ScrollArea::vertical()
            .id_salt("motly_search_users_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let gap = 14.0;
                let avail = ui.available_width().max(220.0);
                let cols = ((avail + gap) / 186.0).floor().max(1.0) as usize;
                let card_w = ((avail - gap * (cols.saturating_sub(1)) as f32) / cols as f32)
                    .max(150.0);
                let card_h = card_w + 56.0;
                for chunk in user_results.chunks(cols) {
                    let row_rect = Rect::from_min_size(ui.cursor().min, vec2(avail, card_h));
                    if !ui.is_rect_visible(row_rect) {
                        let _ = ui.allocate_space(vec2(avail, card_h));
                        ui.add_space(10.0);
                        continue;
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for u in chunk {
                            if user_card(ui, u, card_w, artwork, accent, lang) {
                                action.open_artist = Some(u.id);
                            }
                        }
                    });
                    ui.add_space(10.0);
                }
                if user_has_more {
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        if pill_button(
                            ui,
                            if busy { s.loading } else { s.load_more },
                            false,
                            accent,
                        )
                        .clicked()
                            && !busy
                        {
                            action.load_more_search = true;
                        }
                    });
                }
                ui.add_space(20.0);
            });
        return;
    }

    if results.is_empty() {
        if busy {
            ui.add_space(48.0);
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                paint_spinner(ui.painter(), r.center(), 11.0, time, accent);
            });
        } else if *source == SearchSource::YtMusic {
            empty_state(ui, s.search_empty_title_ytm, s.search_empty_sub_ytm);
        } else {
            empty_state(
                ui,
                s.search_empty_title,
                s.search_empty_sub,
            );
        }
        return;
    }

    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!("{}  ·  {}", s.search_results_label, results.len()))
                .font(bold(20.0))
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if pill_button(ui, s.shuffle_btn, false, accent).clicked() {
                action.play_shuffled_list = Some(results.to_vec());
            }
            if pill_button(ui, s.play_all, true, accent).clicked() {
                action.play_track_in_list = Some((0, results.to_vec()));
            }
        });
    });
    ui.add_space(10.0);

    ScrollArea::vertical()
        .id_salt("motly_search_scroll")
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let rows = virtual_rows_begin(ui, viewport, results.len(), compact);
            for (i, t) in results.iter().enumerate().skip(rows.start).take(rows.len()) {
                let r = track_row(
                    ui,
                    ("sr", i, t.id),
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
                    action.play_single_search_track = Some(t.clone());
                }
                if r.toggle_like {
                    action.toggle_like = Some((t.id, !t.liked));
                }
                if r.enqueue {
                    action.enqueue_track = Some(t.clone());
                }
                if let Some(aid) = r.open_artist {
                    action.open_artist = Some(aid);
                }
            }
            virtual_rows_end(ui, results.len(), &rows, compact);
            if has_more {
                ui.add_space(12.0);
                ui.vertical_centered(|ui| {
                    if pill_button(
                        ui,
                        if busy { s.loading } else { s.load_more },
                        false,
                        accent,
                    )
                    .clicked()
                        && !busy
                    {
                        action.load_more_search = true;
                    }
                });
            }
            ui.add_space(20.0);
        });
}

#[derive(Clone, Default)]
struct LikesFilterCache {
    key: (usize, Option<u64>, Option<u64>, String),
    indices: Arc<Vec<usize>>,
}

/// Zero-allocation case-insensitive substring check (`needle_lower` should already be lowercased,
/// though uppercase ASCII/Unicode in `needle_lower` is also handled gracefully without allocating).
pub(crate) fn contains_case_insensitive(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        if needle_lower.len() > haystack.len() {
            return false;
        }
        return haystack
            .as_bytes()
            .windows(needle_lower.len())
            .any(|w| w.eq_ignore_ascii_case(needle_lower.as_bytes()));
    }

    let mut needle_iter = needle_lower.chars().flat_map(char::to_lowercase);
    let Some(first_needle) = needle_iter.next() else {
        return true;
    };

    let mut hay_iter = haystack.chars().flat_map(char::to_lowercase);
    loop {
        let Some(hc) = hay_iter.next() else {
            return false;
        };
        if hc == first_needle {
            let mut h_rest = hay_iter.clone();
            if needle_iter.clone().all(|nc| h_rest.next() == Some(nc)) {
                return true;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_likes_tab(
    ui: &mut Ui,
    user: Option<&User>,
    tracks: &[Track],
    filter: &mut String,
    has_more: bool,
    busy: bool,
    error: Option<&str>,
    current_id: Option<u64>,
    is_playing: bool,
    compact: bool,
    artwork: &mut ArtworkCache,
    accent: Color32,
    time: f64,
    lang: Language,
    action: &mut MainViewAction,
) {
    let s = tr(lang);
    if user.is_none() {
        empty_state(
            ui,
            s.likes_signin_title,
            s.likes_signin_sub,
        );
        ui.add_space(14.0);
        ui.vertical_centered(|ui| {
            ui.horizontal(|ui| {
                if pill_button(ui, s.signin_with_soundcloud, true, accent).clicked() {
                    action.start_browser_oauth = true;
                }
                if pill_button(ui, s.account_settings_btn, false, accent).clicked() {
                    action.open_account_settings = true;
                }
            });
        });
        return;
    }

    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(s.likes_title)
                .font(bold(22.0))
                .color(TEXT_PRIMARY),
        );
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(tracks_count(lang, tracks.len()))
                .font(regular(13.0))
                .color(TEXT_MUTED),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (rr, rresp) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
            let rresp = rresp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(s.likes_refresh_tip);
            ui.painter().circle_filled(
                rr.center(),
                15.0,
                glass(if rresp.hovered() { 0.14 } else { 0.06 }),
            );
            paint_lucide(ui.ctx(), ui.painter(), LUCIDE_REFRESH, rr.center(), 15.0, TEXT_PRIMARY);
            if rresp.clicked() && !busy {
                action.refresh_likes = true;
            }

            if !tracks.is_empty() {
                // [library] Pin / download all liked tracks for offline playback.
                let ls = crate::library::strings::lib_tr(lang);
                if pill_button(ui, ls.download_btn, false, accent)
                    .on_hover_text(ls.download_offline)
                    .clicked()
                {
                    crate::library::push_ui_action(crate::library::LibraryUiAction::Pin(
                        tracks.to_vec(),
                    ));
                }
                if pill_button(ui, s.shuffle_btn, false, accent).clicked() {
                    action.play_shuffled_list = Some(tracks.to_vec());
                }
                if pill_button(ui, s.play_btn, true, accent).clicked() {
                    action.play_track_in_list = Some((0, tracks.to_vec()));
                }
            }
        });
    });

    ui.add_space(8.0);
    // Sleek pill-styled inline filter box
    let (fr, fclick) = ui.allocate_exact_size(vec2(280.0, 32.0), Sense::click());
    let fclick = fclick.on_hover_cursor(CursorIcon::Text);
    let fid = Id::new("motly_likes_filter_input");
    let f_focused = ui.ctx().memory(|m| m.has_focus(fid));
    ui.painter().rect_filled(
        fr,
        CornerRadius::same(16),
        if f_focused {
            Color32::from_rgba_unmultiplied(12, 15, 24, 224)
        } else {
            Color32::from_rgba_unmultiplied(8, 10, 16, 196)
        },
    );
    ui.painter().rect_stroke(
        fr,
        CornerRadius::same(16),
        Stroke::new(
            1.0_f32,
            if f_focused {
                with_alpha(accent, 0.68)
            } else {
                glass(0.085)
            },
        ),
        StrokeKind::Inside,
    );
    paint_lucide(
        ui.ctx(),
        ui.painter(),
        LUCIDE_SEARCH,
        pos2(fr.left() + 16.0, fr.center().y),
        14.0,
        if f_focused { TEXT_PRIMARY } else { TEXT_MUTED },
    );
    let f_inner = Rect::from_min_max(
        pos2(fr.left() + 32.0, fr.top() + 4.0),
        pos2(fr.right() - 12.0, fr.bottom() - 4.0),
    );
    let f_edit = ui.put(
        f_inner,
        egui::TextEdit::singleline(filter)
            .id(fid)
            .frame(false)
            .font(regular(13.0))
            .hint_text(
                egui::RichText::new(s.likes_filter_hint)
                    .font(regular(13.0))
                    .color(TEXT_MUTED),
            ),
    );
    if fclick.clicked() {
        f_edit.request_focus();
    }
    if let Some(err) = error {
        ui.add_space(6.0);
        ui.label(egui::RichText::new(err).font(regular(13.0)).color(ERROR_RED));
    }
    ui.add_space(8.0);

    let trimmed = filter.trim();
    let matched: Option<Arc<Vec<usize>>> = if trimmed.is_empty() {
        None
    } else {
        let first_id = tracks.first().map(|t| t.id);
        let last_id = tracks.last().map(|t| t.id);
        let cache_id = Id::new("motly_likes_filter_cache");
        Some(ui.ctx().data_mut(|d| {
            let entry = d.get_temp_mut_or_default::<LikesFilterCache>(cache_id);
            let hit = entry.key.0 == tracks.len()
                && entry.key.1 == first_id
                && entry.key.2 == last_id
                && entry.key.3 == *filter;
            if !hit {
                let needle_lower = trimmed.to_lowercase();
                let indices: Vec<usize> = tracks
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, t)| {
                        (contains_case_insensitive(&t.title, &needle_lower)
                            || contains_case_insensitive(&t.artist, &needle_lower))
                        .then_some(idx)
                    })
                    .collect();
                entry.key = (tracks.len(), first_id, last_id, filter.clone());
                entry.indices = Arc::new(indices);
            }
            Arc::clone(&entry.indices)
        }))
    };

    let total = matched.as_ref().map_or(tracks.len(), |m| m.len());
    if total == 0 {
        if busy {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                paint_spinner(ui.painter(), r.center(), 11.0, time, accent);
            });
        } else {
            empty_state(
                ui,
                s.likes_empty_match_title,
                s.likes_empty_match_sub,
            );
        }
        return;
    }

    ScrollArea::vertical()
        .id_salt("motly_likes_scroll")
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let rows = virtual_rows_begin(ui, viewport, total, compact);
            for display_idx in rows.clone() {
                let orig_idx = matched.as_ref().map_or(display_idx, |m| m[display_idx]);
                let track = &tracks[orig_idx];
                let r = track_row(
                    ui,
                    ("lk", orig_idx, track.id),
                    display_idx,
                    track,
                    current_id == Some(track.id),
                    is_playing,
                    false,
                    compact,
                    artwork,
                    accent,
                    time,
                    lang,
                );
                if r.play {
                    let list: Vec<Track> = match &matched {
                        Some(m) => m.iter().filter_map(|&idx| tracks.get(idx).cloned()).collect(),
                        None => tracks.to_vec(),
                    };
                    action.play_track_in_list = Some((display_idx, list));
                }
                if r.toggle_like {
                    action.toggle_like = Some((track.id, !track.liked));
                }
                if r.enqueue {
                    action.enqueue_track = Some(track.clone());
                }
                if let Some(aid) = r.open_artist {
                    action.open_artist = Some(aid);
                }
            }
            virtual_rows_end(ui, total, &rows, compact);
            if has_more {
                ui.add_space(12.0);
                ui.vertical_centered(|ui| {
                    if pill_button(
                        ui,
                        if busy { s.loading } else { s.load_more_likes },
                        false,
                        accent,
                    )
                    .clicked()
                        && !busy
                    {
                        action.load_more_likes = true;
                    }
                });
            }
            ui.add_space(20.0);
        });
}

#[allow(clippy::too_many_arguments)]
fn render_playlists_tab(
    ui: &mut Ui,
    user: Option<&User>,
    playlists: &[Playlist],
    selected: Option<&Playlist>,
    busy: bool,
    error: Option<&str>,
    current_id: Option<u64>,
    is_playing: bool,
    compact: bool,
    artwork: &mut ArtworkCache,
    accent: Color32,
    time: f64,
    lang: Language,
    action: &mut MainViewAction,
) {
    let s = tr(lang);
    if user.is_none() {
        empty_state(
            ui,
            s.playlists_signin_title,
            s.playlists_signin_sub,
        );
        ui.add_space(14.0);
        ui.vertical_centered(|ui| {
            ui.horizontal(|ui| {
                if pill_button(ui, s.signin_with_soundcloud, true, accent).clicked() {
                    action.start_browser_oauth = true;
                }
                if pill_button(ui, s.account_settings_btn, false, accent).clicked() {
                    action.open_account_settings = true;
                }
            });
        });
        return;
    }

    if let Some(pl) = selected {
        let d = render_playlist_detail(
            ui,
            s.playlists_title,
            pl,
            busy,
            current_id,
            is_playing,
            compact,
            artwork,
            accent,
            time,
            lang,
        );
        if d.back {
            action.close_playlist = true;
        }
        if let Some(cid) = d.open_creator {
            action.open_artist = Some(cid);
        }
        if let Some(list) = d.play_all {
            action.play_track_in_list = Some((0, list));
        }
        if let Some(list) = d.play_shuffled {
            action.play_shuffled_list = Some(list);
        }
        if let Some(pair) = d.play_track_at {
            action.play_track_in_list = Some(pair);
        }
        action.toggle_like = d.toggle_like;
        action.enqueue_track = d.enqueue_track;
        if let Some(aid) = d.open_artist {
            action.open_artist = Some(aid);
        }
        return;
    }

    // ── Playlists Responsive Card Grid ───────────────────────────────────────
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(s.playlists_title)
                .font(bold(22.0))
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (rr, rresp) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
            let rresp = rresp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(s.playlists_refresh_tip);
            ui.painter().circle_filled(
                rr.center(),
                15.0,
                glass(if rresp.hovered() { 0.14 } else { 0.06 }),
            );
            paint_lucide(ui.ctx(), ui.painter(), LUCIDE_REFRESH, rr.center(), 15.0, TEXT_PRIMARY);
            if rresp.clicked() && !busy {
                action.refresh_playlists = true;
            }
            // [library] Create new playlist dialog button.
            if pill_button(
                ui,
                crate::library::strings::lib_tr(lang).new_playlist,
                true,
                accent,
            )
            .clicked()
            {
                crate::library::push_ui_action(crate::library::LibraryUiAction::NewPlaylist);
            }
        });
    });

    if let Some(err) = error {
        ui.add_space(6.0);
        ui.label(egui::RichText::new(err).font(regular(13.0)).color(ERROR_RED));
    }
    ui.add_space(12.0);

    if playlists.is_empty() {
        if busy {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                paint_spinner(ui.painter(), r.center(), 11.0, time, accent);
            });
        } else {
            empty_state(
                ui,
                s.playlists_empty_title,
                s.playlists_empty_sub,
            );
        }
        return;
    }

    ScrollArea::vertical()
        .id_salt("motly_pl_grid")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let gap = 14.0;
            let avail = ui.available_width().max(220.0);
            let cols = ((avail + gap) / 186.0).floor().max(1.0) as usize;
            let card_w = ((avail - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(150.0);
            let card_h = card_w + 58.0;

            for chunk in playlists.chunks(cols) {
                let row_rect = Rect::from_min_size(ui.cursor().min, vec2(avail, card_h));
                if !ui.is_rect_visible(row_rect) {
                    let _ = ui.allocate_space(vec2(avail, card_h));
                    ui.add_space(10.0);
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for pl in chunk {
                        let c = playlist_card(ui, pl, card_w, artwork, accent, lang);
                        if c.open {
                            action.open_playlist = Some(pl.id);
                        }
                        if c.play {
                            action.play_playlist = Some(pl.id);
                        }
                    }
                });
                ui.add_space(10.0);
            }
            ui.add_space(20.0);
        });
}

#[allow(clippy::too_many_arguments)]
fn render_queue_tab(
    ui: &mut Ui,
    queue: &[Track],
    queue_index: Option<usize>,
    is_playing: bool,
    compact: bool,
    artwork: &mut ArtworkCache,
    accent: Color32,
    time: f64,
    lang: Language,
    action: &mut MainViewAction,
) {
    let s = tr(lang);
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(s.queue_title)
                .font(bold(22.0))
                .color(TEXT_PRIMARY),
        );
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(tracks_count(lang, queue.len()))
                .font(regular(13.0))
                .color(TEXT_MUTED),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !queue.is_empty() {
                if pill_button(ui, s.clear_btn, false, accent).clicked() {
                    action.clear_queue = true;
                }
                if pill_button(ui, s.shuffle_btn, false, accent).clicked() {
                    action.shuffle_queue = true;
                }
            }
        });
    });
    ui.add_space(12.0);

    if queue.is_empty() {
        empty_state(
            ui,
            s.queue_empty_title,
            s.queue_empty_sub,
        );
        return;
    }

    // [library] Drag-and-drop reorderable Queue list.
    if queue.len() > 1 {
        ui.label(
            egui::RichText::new(crate::library::strings::lib_tr(lang).queue_drag_hint)
                .font(regular(12.0))
                .color(TEXT_MUTED),
        );
        ui.add_space(6.0);
    }
    let q_act = crate::ui::playlist_picker::render_reorderable_queue_list(
        ui,
        "motly_queue_scroll",
        queue,
        queue_index,
        is_playing,
        compact,
        artwork,
        accent,
        time,
        lang,
    );
    action.play_queue_index = q_act.play_index;
    action.toggle_like = q_act.toggle_like;
    action.remove_queue_index = q_act.remove_index;
    if let Some(aid) = q_act.open_artist {
        action.open_artist = Some(aid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::semibold;
    use egui::FontFamily;

    #[test]
    fn contains_case_insensitive_empty_and_ascii_fast_path() {
        assert!(contains_case_insensitive("", ""));
        assert!(contains_case_insensitive("SoundCloud Go+", ""));
        assert!(contains_case_insensitive("Sơn Tùng", ""));

        assert!(contains_case_insensitive("SoundCloud Midnight Mix", "soundcloud"));
        assert!(contains_case_insensitive("SoundCloud Midnight Mix", "midnight"));
        assert!(contains_case_insensitive("SoundCloud Midnight Mix", "mix"));
        assert!(contains_case_insensitive("LO-FI BEATS 2026", "lo-fi beats"));
        assert!(!contains_case_insensitive("short", "longer_needle"));
        assert!(!contains_case_insensitive("SoundCloud", "spotify"));
    }

    #[test]
    fn contains_case_insensitive_vietnamese_diacritics() {
        assert!(contains_case_insensitive(
            "Sơn Tùng M-TP - Chúng Ta Của Hiện Tại",
            "sơn tùng",
        ));
        assert!(contains_case_insensitive(
            "Sơn Tùng M-TP - Chúng Ta Của Hiện Tại",
            "chúng ta của hiện tại",
        ));
        assert!(contains_case_insensitive("Sơn Tùng M-TP", "m-tp"));
        assert!(!contains_case_insensitive("Sơn Tùng M-TP", "son tung"));

        assert!(contains_case_insensitive("NGHÈO THÌ SAO", "nghèo thì"));
        assert!(contains_case_insensitive("NGHÈO THÌ", "nghèo thì"));
        assert!(contains_case_insensitive(
            "Đen Vâu - Mang Tiền Về Cho Mẹ",
            "đen vâu",
        ));
        assert!(contains_case_insensitive("SSơn Tùng", "sơn tùng"));
        assert!(!contains_case_insensitive("NGHÈO THÌ", "giàu thì"));
    }

    #[test]
    fn cached_font_families_share_arc_allocation() {
        let f1 = semibold(12.0);
        let f2 = semibold(16.0);
        let (FontFamily::Name(a), FontFamily::Name(b)) = (&f1.family, &f2.family) else {
            panic!("semibold must return FontFamily::Name");
        };
        assert!(Arc::ptr_eq(a, b));

        let b1 = bold(14.0);
        let b2 = bold(24.0);
        let (FontFamily::Name(c), FontFamily::Name(d)) = (&b1.family, &b2.family) else {
            panic!("bold must return FontFamily::Name");
        };
        assert!(Arc::ptr_eq(c, d));
    }
}
