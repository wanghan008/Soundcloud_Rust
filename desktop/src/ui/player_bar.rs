//! Floating Pill Liquid Glass Player Dock (`CornerRadius::same(22)`):
//! - Inset rounded pill progress seekbar near the top edge with buffering shimmer,
//!   hover knob growth, and frosted glass floating timestamp preview.
//! - Left: 48×48 rounded cover art + bold title / artist + tucked Heart & quality badge.
//! - Center: Shuffle, Prev, spring-scaled Play/Pause sphere, Next, Repeat.
//! - Right: elapsed/total time, EQ/Speed, Queue, sleek Volume bar, Expand Now Playing.

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Margin, Rect, Sense, Stroke,
    StrokeKind, Vec2,
};

use crate::artwork::ArtworkCache;
use crate::audio::{PlaybackSnapshot, SleepMode, SleepStatus}; // [audio]
use crate::i18n::{sleep_countdown_short, sleep_status_banner, tr, view_artist_profile_tip, Language}; // [audio]
use crate::models::{RepeatMode, StreamQuality, Track};
use crate::ui::icons::{
    paint_heart, paint_lucide, paint_pause, paint_play, paint_repeat_one, LUCIDE_CHEVRON_DOWN,
    LUCIDE_CHEVRON_UP, LUCIDE_QUEUE, LUCIDE_REPEAT, LUCIDE_SHUFFLE, LUCIDE_SKIP_BACK,
    LUCIDE_SKIP_FORWARD, LUCIDE_SLIDERS, LUCIDE_TIMER, LUCIDE_VOLUME_HIGH, LUCIDE_VOLUME_LOW,
    LUCIDE_VOLUME_MUTE,
};
use crate::ui::now_playing::render_sleep_popup; // [audio]
use crate::ui::theme::{
    anim_bool, ease_out_cubic, format_duration_secs, glass, lerp_color, regular, semibold, shade,
    spring_scale, with_alpha, glass_modal, text_muted, text_primary, text_secondary,
};
use crate::ui::widgets::{
    paint_artwork, paint_liquid_glass_panel, paint_spinner, paint_text_owned, quality_pill,
    soft_shadow, text_elided,
};

pub const PLAYER_BAR_HEIGHT: f32 = 90.0;

pub struct PlayerBarProps<'a> {
    pub artwork: &'a mut ArtworkCache,
    pub current_track: Option<&'a Track>,
    pub snap: &'a PlaybackSnapshot,
    pub quality: Option<StreamQuality>,
    pub buffering: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub eq_or_speed_active: bool,
    pub now_playing_open: bool,
    pub queue_open: bool,
    pub drag_seek: &'a mut Option<f64>,
    pub volume: &'a mut f32,
    pub muted_restore: &'a mut Option<f32>,
    pub accent: Color32,
    pub dominant_tint: Color32,
    pub time: f64,
    pub lang: Language,
    // [audio]
    pub sleep_status: Option<SleepStatus>,
}

#[derive(Default)]
pub struct PlayerBarAction {
    pub toggle_play: bool,
    pub next: bool,
    pub prev: bool,
    pub toggle_shuffle: bool,
    pub cycle_repeat: bool,
    pub seek_secs: Option<f64>,
    pub volume_changed: Option<f32>,
    pub volume_committed: Option<f32>,
    pub toggle_like: Option<(u64, bool)>,
    pub toggle_now_playing: bool,
    pub open_queue: bool,
    pub open_audio_settings: bool,
    pub open_artist: Option<u64>,
    // [audio]
    pub set_sleep_timer: Option<Option<SleepMode>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarTimeMode {
    Hidden,
    CompactElapsed,
    FullElapsedTotal,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerBarLayout {
    pub cx: f32,
    pub cy: f32,
    #[cfg_attr(not(test), allow(dead_code))]
    pub transport_half: f32,
    pub skip_offset: f32,
    pub outer_offset: f32,
    pub skip_hit: f32,
    pub outer_hit: f32,
    pub left_limit: f32,
    pub text_x: f32,
    pub max_text_w: f32,
    pub artist_max_w: f32,
    pub show_quality_pill: bool,
    #[cfg_attr(not(test), allow(dead_code))]
    pub right_min: f32,
    pub np_x: Option<f32>,
    pub vol_rect: Option<Rect>,
    pub mute_x: Option<f32>,
    pub queue_x: Option<f32>,
    pub eq_x: Option<f32>,
    pub sleep_rect: Option<Rect>,
    pub time_right: f32,
    pub time_mode: BarTimeMode,
}

/// Pure responsive geometry solver for the floating player dock across `640px..=4K` widths.
pub fn compute_player_bar_layout(
    row: Rect,
    quality: Option<StreamQuality>,
    has_sleep: bool,
    has_duration: bool,
) -> PlayerBarLayout {
    let cy = row.center().y;
    let cx = row.center().x;
    let t_wide = ((row.width() - 580.0) / (960.0 - 580.0)).clamp(0.0, 1.0);

    let transport_half = egui::lerp(102.0..=128.0, t_wide);
    let skip_offset = egui::lerp(46.0..=56.0, t_wide);
    let outer_offset = egui::lerp(86.0..=104.0, t_wide);
    let skip_hit = egui::lerp(32.0..=34.0, t_wide);
    let outer_hit = egui::lerp(30.0..=32.0, t_wide);

    let left_gap = egui::lerp(8.0..=16.0, t_wide);
    let left_limit = cx - transport_half - left_gap;
    let text_x = row.left() + 48.0 + egui::lerp(10.0..=13.0, t_wide);
    let heart_reserve = egui::lerp(34.0..=42.0, t_wide);
    let max_text_w = (left_limit - text_x - heart_reserve).max(28.0);
    let q_reserve = match quality {
        Some(StreamQuality::Preview) => 94.0,
        Some(_) => 68.0,
        None => 0.0,
    };
    let show_quality_pill = quality.is_some() && max_text_w >= q_reserve + 76.0;
    let artist_max_w = if show_quality_pill {
        max_text_w - q_reserve
    } else {
        max_text_w
    };

    let right_gap = egui::lerp(8.0..=14.0, t_wide);
    let right_min = cx + transport_half + right_gap;

    let np_cand = row.right() - 16.0;
    let np_x = (np_cand - 16.0 > right_min).then_some(np_cand);

    let vol_w = egui::lerp(46.0..=82.0, t_wide);
    let step_after_np = egui::lerp(24.0..=36.0, t_wide);
    let vol_cand = Rect::from_center_size(
        pos2(np_cand - step_after_np - vol_w * 0.5, cy),
        vec2(vol_w, 22.0),
    );
    let vol_rect = (np_x.is_some() && vol_cand.left() > right_min).then_some(vol_cand);

    let mute_gap = egui::lerp(15.0..=18.0, t_wide);
    let mute_cand = vol_cand.left() - mute_gap;
    let mute_x = (vol_rect.is_some() && mute_cand - 15.0 > right_min).then_some(mute_cand);

    let icon_step = egui::lerp(30.0..=34.0, t_wide);
    let queue_cand = mute_cand - icon_step;
    let queue_x = (mute_x.is_some() && queue_cand - 15.0 > right_min).then_some(queue_cand);

    let eq_cand = queue_cand - icon_step;
    let eq_x = (queue_x.is_some() && eq_cand - 15.0 > right_min).then_some(eq_cand);

    let mut sleep_rect = None;
    let mut time_right = right_min;
    if let Some(ex) = eq_x {
        let anchor_right = ex - egui::lerp(18.0..=20.0, t_wide);
        time_right = anchor_right;
        let avail = anchor_right - right_min;
        if has_sleep {
            let pill_w = if avail >= 68.0 {
                Some(64.0)
            } else if avail >= 52.0 {
                Some(52.0)
            } else {
                None
            };
            if let Some(w) = pill_w {
                let sl_left = anchor_right - w;
                sleep_rect = Some(Rect::from_min_size(pos2(sl_left, cy - 14.0), vec2(w, 28.0)));
                time_right = sl_left - egui::lerp(8.0..=12.0, t_wide);
            }
        } else {
            let sl_left = anchor_right - 30.0;
            let room_with_timer = sl_left - egui::lerp(8.0..=12.0, t_wide) - right_min;
            if (!has_duration && sl_left > right_min + 4.0)
                || (has_duration && room_with_timer >= 52.0)
            {
                sleep_rect = Some(Rect::from_min_size(
                    pos2(sl_left, cy - 14.0),
                    vec2(30.0, 28.0),
                ));
                time_right = sl_left - egui::lerp(8.0..=12.0, t_wide);
            }
        }
    }

    let time_avail = time_right - right_min;
    let time_mode = if !has_duration {
        BarTimeMode::Hidden
    } else if time_avail > 86.0 {
        BarTimeMode::FullElapsedTotal
    } else if time_avail >= 52.0 {
        BarTimeMode::CompactElapsed
    } else {
        BarTimeMode::Hidden
    };

    PlayerBarLayout {
        cx,
        cy,
        transport_half,
        skip_offset,
        outer_offset,
        skip_hit,
        outer_hit,
        left_limit,
        text_x,
        max_text_w,
        artist_max_w,
        show_quality_pill,
        right_min,
        np_x,
        vol_rect,
        mute_x,
        queue_x,
        eq_x,
        sleep_rect,
        time_right,
        time_mode,
    }
}

pub fn render_player_bar(ctx: &egui::Context, props: PlayerBarProps<'_>) -> PlayerBarAction {
    let mut action = PlayerBarAction::default();
    let s = tr(props.lang);

    let frame = egui::Frame::NONE
        .fill(Color32::TRANSPARENT)
        .inner_margin(Margin {
            left: 10,
            right: 10,
            top: 2,
            bottom: 10,
        });

    egui::TopBottomPanel::bottom("motly_player_bar")
        .exact_height(PLAYER_BAR_HEIGHT)
        .resizable(false)
        .frame(frame)
        .show_separator_line(false)
        .show(ctx, |ui| {
            let dock = ui.max_rect();
            paint_liquid_glass_panel(ui.painter(), dock, 20, 214, props.dominant_tint, true);

            let duration = props.snap.duration_secs.max(0.0);
            let display_pos = props
                .drag_seek
                .unwrap_or(props.snap.position_secs)
                .clamp(0.0, duration.max(1.0));
            let frac = if duration > 0.0 {
                (display_pos / duration).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };

            // ── 1. Inset Rounded Pill Seek Progress Bar ─────────────────────
            let seek_left = dock.left() + 24.0;
            let seek_right = dock.right() - 24.0;
            let seek_w = (seek_right - seek_left).max(60.0);
            let hit_rect = Rect::from_min_size(pos2(seek_left, dock.top() + 3.0), vec2(seek_w, 16.0));
            let seek_resp = ui
                .interact(hit_rect, Id::new("motly_seek_line"), Sense::click_and_drag())
                .on_hover_cursor(if duration > 0.0 {
                    CursorIcon::PointingHand
                } else {
                    CursorIcon::Default
                });
            let sh = ease_out_cubic(anim_bool(
                ctx,
                Id::new("motly_seek_h"),
                seek_resp.hovered() || seek_resp.dragged(),
                0.14,
            ));
            let line_h = 3.4 + 2.4 * sh;
            let track_line = Rect::from_center_size(
                pos2(hit_rect.center().x, dock.top() + 10.5),
                vec2(seek_w, line_h),
            );
            let pill_cr = CornerRadius::same(3);
            ui.painter().rect_filled(track_line, pill_cr, glass(0.11));

            // Animated shimmer wave while buffering uncached/HLS seek segments
            if props.buffering {
                let sweep = ((props.time * 0.9) % 1.0) as f32;
                let shim_w = seek_w * 0.28;
                let s0 = (track_line.left() + (seek_w + shim_w) * sweep - shim_w)
                    .clamp(track_line.left(), track_line.right());
                let s1 = (s0 + shim_w).clamp(track_line.left(), track_line.right());
                if s1 > s0 + 2.0 {
                    let shim_r = Rect::from_min_max(
                        pos2(s0, track_line.top()),
                        pos2(s1, track_line.bottom()),
                    );
                    ui.painter()
                        .rect_filled(shim_r, pill_cr, with_alpha(props.accent, 0.45));
                }
            }

            let filled_w = seek_w * frac;
            if filled_w > 1.0 {
                let filled_rect =
                    Rect::from_min_size(track_line.min, vec2(filled_w, track_line.height()));
                ui.painter().rect_filled(filled_rect, pill_cr, props.accent);
            }

            if duration > 0.0 {
                if let Some(p) = seek_resp.interact_pointer_pos() {
                    let t = ((p.x - seek_left) / seek_w).clamp(0.0, 1.0) as f64 * duration;
                    if seek_resp.dragged() {
                        *props.drag_seek = Some(t);
                    }
                    if seek_resp.drag_stopped() || seek_resp.clicked() {
                        *props.drag_seek = None;
                        action.seek_secs = Some(t);
                    }
                }
                if sh > 0.02 {
                    let over = ctx.layer_painter(egui::LayerId::new(
                        egui::Order::Foreground,
                        Id::new("motly_seek_over"),
                    ));
                    let knob = pos2(seek_left + filled_w, track_line.center().y);
                    over.circle_filled(knob, 8.5 * sh, with_alpha(props.accent, 0.30 * sh));
                    over.circle_filled(knob, 6.0 * sh, props.accent);
                    over.circle_filled(knob, 2.5 * sh, Color32::WHITE);

                    if let Some(hp) = seek_resp.hover_pos() {
                        let hover_t = ((hp.x - seek_left) / seek_w).clamp(0.0, 1.0) as f64 * duration;
                        let tip_str = format_duration_secs(hover_t);
                        let g = ui
                            .painter()
                            .layout_no_wrap(tip_str, semibold(11.5), Color32::WHITE);
                        let tip_w = g.size().x + 16.0;
                        let tip_h = g.size().y + 8.0;
                        let tip_x = hp
                            .x
                            .clamp(seek_left + tip_w * 0.5, seek_right - tip_w * 0.5);
                        let bg = Rect::from_center_size(
                            pos2(tip_x, dock.top() - 12.0),
                            vec2(tip_w, tip_h),
                        );
                        soft_shadow(&over, bg, 8.0, 12.0, 0.40 * sh);
                        over.rect_filled(bg, CornerRadius::same(8), with_alpha(glass_modal(), 0.94 * sh));
                        over.rect_stroke(
                            bg,
                            CornerRadius::same(8),
                            Stroke::new(1.0_f32, glass(0.18 * sh)),
                            StrokeKind::Inside,
                        );
                        over.galley(bg.center() - g.size() * 0.5, g, Color32::WHITE);
                    }
                }
            }

            // Inner layout row inside the floating dock
            let row = Rect::from_min_max(
                pos2(dock.left() + 18.0, dock.top() + 14.0),
                pos2(dock.right() - 18.0, dock.bottom() - 6.0),
            );
            let layout = compute_player_bar_layout(
                row,
                props.quality,
                props.sleep_status.is_some(),
                duration > 0.0,
            );
            let cy = layout.cy;
            let cx = layout.cx;

            // ── 2. Center: Transport Controls with Spring Feedback ───────────
            let play_center = pos2(cx, cy);
            let play_rect = Rect::from_center_size(play_center, Vec2::splat(44.0));
            let play_resp = ui
                .interact(play_rect, Id::new("motly_play_btn"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let play_resp = if play_resp.hovered() {
                play_resp.on_hover_text(if props.snap.is_playing {
                    s.pause_space_tip
                } else {
                    s.play_space_tip
                })
            } else {
                play_resp
            };
            let play_h = ease_out_cubic(anim_bool(
                ctx,
                Id::new("motly_play_h"),
                play_resp.hovered(),
                0.14,
            ));
            let play_sc = spring_scale(
                ctx,
                Id::new("motly_play_spring"),
                play_resp.hovered(),
                play_resp.is_pointer_button_down_on(),
            );
            let disc_r = 20.0 * play_sc;
            let halo_a = if props.snap.is_playing {
                0.18 + 0.12 * play_h
            } else {
                0.22 * play_h
            };
            if halo_a > 0.01 {
                ui.painter().circle_filled(
                    play_center,
                    disc_r + 4.5 + 1.5 * play_h,
                    with_alpha(props.accent, halo_a),
                );
            }
            soft_shadow(
                ui.painter(),
                Rect::from_center_size(play_center, Vec2::splat(disc_r * 2.0)),
                disc_r,
                14.0,
                0.38,
            );
            let disc_fill = lerp_color(Color32::WHITE, props.accent, 0.12 * play_h);
            ui.painter().circle_filled(play_center, disc_r, disc_fill);
            let glyph_col = Color32::from_rgb(9, 11, 16);
            if props.buffering {
                paint_spinner(ui.painter(), play_center, 9.0, props.time, glyph_col);
            } else if props.snap.is_playing {
                paint_pause(ui.painter(), play_center, 8.0, glyph_col);
            } else {
                paint_play(
                    ui.painter(),
                    play_center + vec2(1.2, 0.0),
                    8.4,
                    glyph_col,
                );
            }
            if play_resp.clicked() {
                action.toggle_play = true;
            }

            if transport_icon(
                ui,
                pos2(cx - layout.skip_offset, cy),
                layout.skip_hit,
                19.0,
                "motly_prev",
                s.prev_tip,
                false,
                props.accent,
                |c, p, pt, sz, col| paint_lucide(c, p, LUCIDE_SKIP_BACK, pt, sz, col),
            ) {
                action.prev = true;
            }
            if transport_icon(
                ui,
                pos2(cx + layout.skip_offset, cy),
                layout.skip_hit,
                19.0,
                "motly_next",
                s.next_tip,
                false,
                props.accent,
                |c, p, pt, sz, col| paint_lucide(c, p, LUCIDE_SKIP_FORWARD, pt, sz, col),
            ) {
                action.next = true;
            }
            if transport_icon(
                ui,
                pos2(cx - layout.outer_offset, cy),
                layout.outer_hit,
                16.5,
                "motly_shuffle",
                s.shuffle_tip,
                props.shuffle,
                props.accent,
                |c, p, pt, sz, col| paint_lucide(c, p, LUCIDE_SHUFFLE, pt, sz, col),
            ) {
                action.toggle_shuffle = true;
            }
            let rep_active = props.repeat != RepeatMode::Off;
            let rep_one = props.repeat == RepeatMode::One;
            if transport_icon(
                ui,
                pos2(cx + layout.outer_offset, cy),
                layout.outer_hit,
                16.5,
                "motly_repeat",
                props.repeat.label(props.lang),
                rep_active,
                props.accent,
                |c, p, pt, sz, col| {
                    if rep_one {
                        paint_repeat_one(c, p, pt, sz, col);
                    } else {
                        paint_lucide(c, p, LUCIDE_REPEAT, pt, sz, col);
                    }
                },
            ) {
                action.cycle_repeat = true;
            }

            // ── 3. Left: Active Track Cover + Metadata + Heart + Quality ─────
            let left_limit = layout.left_limit;
            if let Some(track) = props.current_track {
                let art_rect = Rect::from_center_size(pos2(row.left() + 24.0, cy), Vec2::splat(48.0));
                let art_resp = ui
                    .interact(art_rect, Id::new("motly_bar_art"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                let art_resp = if art_resp.hovered() {
                    art_resp.on_hover_text(if props.now_playing_open {
                        s.close_now_playing_tip
                    } else {
                        s.now_playing_tip
                    })
                } else {
                    art_resp
                };
                let ah = ease_out_cubic(anim_bool(
                    ctx,
                    Id::new("motly_bar_art_h"),
                    art_resp.hovered(),
                    0.14,
                ));
                paint_artwork(ui, props.artwork, track.artwork_url.as_deref(), art_rect, 10.0);
                if ah > 0.02 {
                    ui.painter()
                        .rect_filled(art_rect, CornerRadius::same(10), shade(0.45 * ah));
                    paint_lucide(
                        ctx,
                        ui.painter(),
                        if props.now_playing_open {
                            LUCIDE_CHEVRON_DOWN
                        } else {
                            LUCIDE_CHEVRON_UP
                        },
                        art_rect.center(),
                        18.0,
                        with_alpha(Color32::WHITE, ah),
                    );
                }
                if art_resp.clicked() {
                    action.toggle_now_playing = true;
                }

                let text_x = layout.text_x;
                let max_text_w = layout.max_text_w;
                let title_rect = text_elided(
                    ui,
                    pos2(text_x, cy - 17.5),
                    &track.title,
                    semibold(14.0),
                    text_primary(),
                    max_text_w,
                );
                let artist_rect = text_elided(
                    ui,
                    pos2(text_x, cy + 3.0),
                    &track.artist,
                    regular(12.5),
                    text_secondary(),
                    layout.artist_max_w,
                );
                if let Some(aid) = track.artist_id.filter(|&id| id > 0) {
                    let aresp = ui
                        .interact(
                            artist_rect.expand2(vec2(2.0, 2.0)),
                            Id::new(("motly_bar_artist", track.id)),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let aresp = if aresp.hovered() {
                        aresp.on_hover_text(view_artist_profile_tip(props.lang, &track.artist))
                    } else {
                        aresp
                    };
                    if aresp.hovered() {
                        ui.painter().line_segment(
                            [
                                pos2(artist_rect.left(), artist_rect.bottom() - 1.0),
                                pos2(artist_rect.right(), artist_rect.bottom() - 1.0),
                            ],
                            Stroke::new(1.0_f32, with_alpha(props.accent, 0.78)),
                        );
                    }
                    if aresp.clicked() {
                        action.open_artist = Some(aid);
                    }
                }

                let mut text_right = title_rect.right().max(artist_rect.right());
                if layout.show_quality_pill {
                    if let Some(q) = props.quality {
                        let q_x = artist_rect.right() + 8.0;
                        let min_room = if q.is_preview() { 76.0 } else { 56.0 };
                        if q_x + min_room <= left_limit - 28.0 {
                            let w = quality_pill(
                                ui.painter(),
                                pos2(q_x, artist_rect.center().y),
                                q,
                                props.accent,
                            );
                            if q.is_preview() {
                                let pill_rect = Rect::from_min_size(
                                    pos2(q_x, artist_rect.center().y - 10.0),
                                    vec2(w, 20.0),
                                );
                                let presp = ui.interact(
                                    pill_rect,
                                    Id::new("motly_bar_preview_pill"),
                                    Sense::hover(),
                                );
                                if presp.hovered() {
                                    presp.on_hover_text(s.preview_badge_tip);
                                }
                            }
                            text_right = text_right.max(q_x + w);
                        }
                    }
                }

                let heart_x = (text_right + 20.0).min(left_limit - 16.0);
                if heart_x > text_x + 24.0 && heart_x + 16.0 <= left_limit + 0.5 {
                    let heart_c = pos2(heart_x, cy);
                    let heart_r = Rect::from_center_size(heart_c, Vec2::splat(32.0));
                    let hresp = ui
                        .interact(heart_r, Id::new("motly_bar_like"), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let hresp = if hresp.hovered() {
                        hresp.on_hover_text(if track.liked { s.unlike_tip } else { s.like_tip })
                    } else {
                        hresp
                    };
                    let hh = ease_out_cubic(anim_bool(
                        ctx,
                        Id::new("motly_bar_like_h"),
                        hresp.hovered(),
                        0.14,
                    ));
                    let pop = spring_scale(
                        ctx,
                        Id::new("motly_bar_like_sp"),
                        hresp.hovered(),
                        hresp.is_pointer_button_down_on(),
                    );
                    if hh > 0.01 {
                        ui.painter()
                            .circle_filled(heart_c, 15.0, glass(0.11 * hh));
                    }
                    let hcol = if track.liked {
                        props.accent
                    } else {
                        lerp_color(text_secondary(), text_primary(), hh)
                    };
                    paint_heart(ctx, ui.painter(), heart_c, 15.5 * pop, track.liked, hcol);
                    if hresp.clicked() {
                        action.toggle_like = Some((track.id, !track.liked));
                    }
                }
            } else {
                let ready_max_w = (left_limit - (row.left() + 6.0)).max(40.0);
                text_elided(
                    ui,
                    pos2(row.left() + 6.0, cy - 8.5),
                    s.ready_to_play,
                    regular(13.0),
                    text_muted(),
                    ready_max_w,
                );
            }

            // ── 4. Right: Time + Sleep + EQ/Speed + Queue + Volume + Expand ──
            if let Some(np_x) = layout.np_x {
                if transport_icon(
                    ui,
                    pos2(np_x, cy),
                    32.0,
                    17.5,
                    "motly_bar_np_btn",
                    if props.now_playing_open {
                        s.close_now_playing_tip
                    } else {
                        s.now_playing_tip
                    },
                    props.now_playing_open,
                    props.accent,
                    |c, p, pt, sz, col| {
                        paint_lucide(
                            c,
                            p,
                            if props.now_playing_open {
                                LUCIDE_CHEVRON_DOWN
                            } else {
                                LUCIDE_CHEVRON_UP
                            },
                            pt,
                            sz,
                            col,
                        )
                    },
                ) {
                    action.toggle_now_playing = true;
                }
            }

            if let Some(vol_rect) = layout.vol_rect {
                let vol_w = vol_rect.width();
                let vol_resp = ui
                    .interact(vol_rect, Id::new("motly_vol_slider"), Sense::click_and_drag())
                    .on_hover_cursor(CursorIcon::PointingHand);
                let vh = ease_out_cubic(anim_bool(
                    ctx,
                    Id::new("motly_vol_h"),
                    vol_resp.hovered() || vol_resp.dragged(),
                    0.14,
                ));
                let track_h = 3.5 + 1.5 * vh;
                let bar_r = Rect::from_center_size(vol_rect.center(), vec2(vol_w, track_h));
                ui.painter()
                    .rect_filled(bar_r, CornerRadius::same(3), glass(0.14));
                let v_frac = props.volume.clamp(0.0, 1.0);
                let fill_col = lerp_color(glass(0.86), props.accent, vh);
                if v_frac > 0.005 {
                    let filled = Rect::from_min_size(bar_r.min, vec2(vol_w * v_frac, track_h));
                    ui.painter()
                        .rect_filled(filled, CornerRadius::same(3), fill_col);
                }
                if vh > 0.02 {
                    ui.painter().circle_filled(
                        pos2(bar_r.left() + vol_w * v_frac, bar_r.center().y),
                        5.2 * vh,
                        Color32::WHITE,
                    );
                }
                if let Some(p) = vol_resp.interact_pointer_pos() {
                    if vol_resp.dragged() || vol_resp.clicked() {
                        let nv = ((p.x - bar_r.left()) / vol_w).clamp(0.0, 1.0);
                        *props.volume = nv;
                        if nv > 0.0 {
                            *props.muted_restore = None;
                        }
                        action.volume_changed = Some(nv);
                    }
                }
                if vol_resp.drag_stopped() || vol_resp.clicked() {
                    action.volume_committed = Some(*props.volume);
                }
            }

            if let Some(mute_x) = layout.mute_x {
                let vol_path = if *props.volume <= 0.001 {
                    LUCIDE_VOLUME_MUTE
                } else if *props.volume < 0.5 {
                    LUCIDE_VOLUME_LOW
                } else {
                    LUCIDE_VOLUME_HIGH
                };
                if transport_icon(
                    ui,
                    pos2(mute_x, cy),
                    30.0,
                    16.5,
                    "motly_mute",
                    if *props.volume <= 0.001 {
                        s.unmute_tip
                    } else {
                        s.mute_tip
                    },
                    false,
                    props.accent,
                    |c, p, pt, sz, col| paint_lucide(c, p, vol_path, pt, sz, col),
                ) {
                    if *props.volume > 0.001 {
                        *props.muted_restore = Some(*props.volume);
                        *props.volume = 0.0;
                    } else {
                        *props.volume = props.muted_restore.take().unwrap_or(0.75);
                    }
                    action.volume_changed = Some(*props.volume);
                    action.volume_committed = Some(*props.volume);
                }
            }

            if let Some(queue_x) = layout.queue_x {
                if transport_icon(
                    ui,
                    pos2(queue_x, cy),
                    30.0,
                    16.5,
                    "motly_bar_queue",
                    s.nav_queue,
                    props.queue_open,
                    props.accent,
                    |c, p, pt, sz, col| paint_lucide(c, p, LUCIDE_QUEUE, pt, sz, col),
                ) {
                    action.open_queue = true;
                }
            }

            if let Some(eq_x) = layout.eq_x {
                if transport_icon(
                    ui,
                    pos2(eq_x, cy),
                    30.0,
                    16.0,
                    "motly_bar_eq",
                    s.audio_eq_speed_tip,
                    props.eq_or_speed_active,
                    props.accent,
                    |c, p, pt, sz, col| paint_lucide(c, p, LUCIDE_SLIDERS, pt, sz, col),
                ) {
                    action.open_audio_settings = true;
                }
            }

            // [audio] Sleep Timer button + live countdown pill in dock
            if let Some(sl_rect) = layout.sleep_rect {
                let sl_resp = ui
                    .interact(sl_rect, Id::new("motly_bar_sleep"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                let sl_resp = if sl_resp.hovered() {
                    let sl_tip = if let Some(st) = props.sleep_status {
                        sleep_status_banner(
                            props.lang,
                            st.remaining_secs,
                            st.mode == SleepMode::EndOfTrack,
                        )
                    } else {
                        s.sleep_timer_title.to_owned()
                    };
                    sl_resp.on_hover_text(sl_tip)
                } else {
                    sl_resp
                };
                let sl_h = ease_out_cubic(anim_bool(
                    ctx,
                    sl_resp.id.with("h"),
                    sl_resp.hovered(),
                    0.12,
                ));
                if let Some(st) = props.sleep_status {
                    let compact_badge = sl_rect.width() < 60.0;
                    ui.painter().rect_filled(
                        sl_rect,
                        CornerRadius::same(14),
                        with_alpha(props.accent, 0.20 + 0.08 * sl_h),
                    );
                    paint_lucide(
                        ctx,
                        ui.painter(),
                        LUCIDE_TIMER,
                        pos2(
                            sl_rect.left() + if compact_badge { 10.0 } else { 12.0 },
                            cy,
                        ),
                        if compact_badge { 12.0 } else { 13.0 },
                        props.accent,
                    );
                    let cd = sleep_countdown_short(
                        props.lang,
                        st.remaining_secs,
                        st.mode == SleepMode::EndOfTrack,
                    );
                    paint_text_owned(
                        ui.painter(),
                        pos2(
                            sl_rect.left() + if compact_badge { 19.0 } else { 22.0 },
                            cy,
                        ),
                        Align2::LEFT_CENTER,
                        cd,
                        semibold(if compact_badge { 10.5 } else { 11.0 }),
                        text_primary(),
                    );
                } else {
                    if sl_h > 0.01 {
                        ui.painter()
                            .circle_filled(sl_rect.center(), 14.0, glass(0.11 * sl_h));
                    }
                    paint_lucide(
                        ctx,
                        ui.painter(),
                        LUCIDE_TIMER,
                        sl_rect.center(),
                        15.5,
                        lerp_color(text_secondary(), Color32::WHITE, sl_h),
                    );
                }
                if let Some(choice) = render_sleep_popup(&sl_resp, props.sleep_status, props.lang) {
                    action.set_sleep_timer = Some(choice);
                }
            }

            if layout.time_mode != BarTimeMode::Hidden {
                let mut time_str = String::with_capacity(18);
                push_duration_secs(&mut time_str, display_pos);
                if layout.time_mode == BarTimeMode::FullElapsedTotal {
                    time_str.push_str(" / ");
                    push_duration_secs(&mut time_str, duration);
                }
                paint_text_owned(
                    ui.painter(),
                    pos2(layout.time_right, cy),
                    Align2::RIGHT_CENTER,
                    time_str,
                    regular(if layout.time_mode == BarTimeMode::CompactElapsed {
                        11.5
                    } else {
                        12.0
                    }),
                    text_secondary(),
                );
            }
        });

    action
}

fn push_duration_secs(out: &mut String, secs: f64) {
    use std::fmt::Write as _;
    if !secs.is_finite() || secs <= 0.0 {
        out.push_str("0:00");
        return;
    }
    let total = secs.round() as u64;
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let rem_secs = total % 60;
    if hours > 0 {
        let _ = write!(out, "{hours}:{mins:02}:{rem_secs:02}");
    } else {
        let _ = write!(out, "{mins}:{rem_secs:02}");
    }
}

#[allow(clippy::too_many_arguments)]
fn transport_icon(
    ui: &mut egui::Ui,
    center: egui::Pos2,
    hit_size: f32,
    icon_size: f32,
    id_salt: &str,
    tooltip: &str,
    active: bool,
    accent: Color32,
    draw: impl FnOnce(&egui::Context, &egui::Painter, egui::Pos2, f32, Color32),
) -> bool {
    let rect = Rect::from_center_size(center, Vec2::splat(hit_size));
    let resp = ui
        .interact(rect, Id::new(id_salt), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let resp = if resp.hovered() {
        resp.on_hover_text(tooltip)
    } else {
        resp
    };
    let h = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12));
    let sc = spring_scale(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    if h > 0.01 {
        ui.painter()
            .circle_filled(center, hit_size * 0.46, glass(0.11 * h));
    }
    let col = if active {
        accent
    } else {
        lerp_color(text_secondary(), Color32::WHITE, h)
    };
    draw(ui.ctx(), ui.painter(), center, icon_size * sc, col);
    if active {
        ui.painter()
            .circle_filled(pos2(center.x, rect.bottom() - 1.5), 2.0, accent);
    }
    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row_for_window_width(win_w: f32) -> Rect {
        // Outer dock margin is left:10, right:10; inner row inset is 18px each side.
        let dock_left = 10.0;
        let dock_right = (win_w - 10.0).max(dock_left + 80.0);
        Rect::from_min_max(
            pos2(dock_left + 18.0, 20.0),
            pos2(dock_right - 18.0, 82.0),
        )
    }

    fn assert_non_overlapping(l: &PlayerBarLayout, win_w: f32) {
        let shuffle_left = l.cx - l.outer_offset - l.outer_hit * 0.5;
        let shuffle_right = l.cx - l.outer_offset + l.outer_hit * 0.5;
        let prev_left = l.cx - l.skip_offset - l.skip_hit * 0.5;
        let prev_right = l.cx - l.skip_offset + l.skip_hit * 0.5;
        let play_left = l.cx - 22.0;
        let play_right = l.cx + 22.0;
        let next_left = l.cx + l.skip_offset - l.skip_hit * 0.5;
        let next_right = l.cx + l.skip_offset + l.skip_hit * 0.5;
        let repeat_left = l.cx + l.outer_offset - l.outer_hit * 0.5;
        let repeat_right = l.cx + l.outer_offset + l.outer_hit * 0.5;

        assert!(l.left_limit <= shuffle_left, "left_limit overlapped shuffle at {win_w}");
        assert!(shuffle_right < prev_left, "shuffle overlapped prev at {win_w}");
        assert!(prev_right < play_left, "prev overlapped play at {win_w}");
        assert!(play_right < next_left, "play overlapped next at {win_w}");
        assert!(next_right < repeat_left, "next overlapped repeat at {win_w}");
        assert!(repeat_right <= l.right_min, "repeat overlapped right_min at {win_w}");

        let mut prev_right_edge = l.right_min;
        if let Some(sl) = l.sleep_rect {
            assert!(sl.left() >= prev_right_edge, "sleep overlapped center at {win_w}");
            prev_right_edge = sl.right();
        }
        if let Some(eq_x) = l.eq_x {
            assert!(eq_x - 15.0 >= prev_right_edge, "eq overlapped left neighbor at {win_w}");
            prev_right_edge = eq_x + 15.0;
        }
        if let Some(q_x) = l.queue_x {
            assert!(q_x - 15.0 >= prev_right_edge - 0.01, "queue overlapped eq at {win_w}");
            prev_right_edge = q_x + 15.0;
        }
        if let Some(m_x) = l.mute_x {
            assert!(m_x - 15.0 >= prev_right_edge - 0.01, "mute overlapped queue at {win_w}");
            prev_right_edge = m_x + 15.0;
        }
        if let Some(vr) = l.vol_rect {
            assert!(vr.left() >= prev_right_edge - 0.01, "vol overlapped mute at {win_w}");
            prev_right_edge = vr.right();
        }
        if let Some(np_x) = l.np_x {
            assert!(np_x - 16.0 >= prev_right_edge, "np overlapped vol at {win_w}");
        }
    }

    #[test]
    fn player_bar_never_overlaps_at_640_860_and_1280px() {
        for &w in &[520.0_f32, 640.0, 720.0, 860.0, 945.0, 1280.0] {
            let l = compute_player_bar_layout(
                row_for_window_width(w),
                Some(StreamQuality::Hq256),
                false,
                true,
            );
            assert_non_overlapping(&l, w);
            let l_sleep = compute_player_bar_layout(
                row_for_window_width(w),
                Some(StreamQuality::Preview),
                true,
                true,
            );
            assert_non_overlapping(&l_sleep, w);
        }
    }

    #[test]
    fn narrow_640px_keeps_artist_width_and_all_primary_right_controls() {
        let l = compute_player_bar_layout(
            row_for_window_width(640.0),
            Some(StreamQuality::Preview),
            false,
            true,
        );
        assert!(!l.show_quality_pill);
        assert_eq!(l.artist_max_w, l.max_text_w);
        assert!(l.eq_x.is_some());
        assert!(l.queue_x.is_some());
        assert!(l.mute_x.is_some());
        assert!(l.vol_rect.is_some());
        assert!(l.np_x.is_some());
    }

    #[test]
    fn medium_860px_shows_compact_timestamp_and_1280px_shows_full() {
        let l_860 = compute_player_bar_layout(
            row_for_window_width(860.0),
            Some(StreamQuality::Hq256),
            false,
            true,
        );
        assert_eq!(l_860.time_mode, BarTimeMode::CompactElapsed);
        assert!(l_860.show_quality_pill);

        let l_860_sleep = compute_player_bar_layout(
            row_for_window_width(860.0),
            Some(StreamQuality::Hq256),
            true,
            true,
        );
        assert!(l_860_sleep.sleep_rect.is_some());

        let l_1280 = compute_player_bar_layout(
            row_for_window_width(1280.0),
            Some(StreamQuality::Hq256),
            false,
            true,
        );
        assert_eq!(l_1280.time_mode, BarTimeMode::FullElapsedTotal);
        assert!(l_1280.sleep_rect.is_some());
        assert!(l_1280.show_quality_pill);
    }
}
