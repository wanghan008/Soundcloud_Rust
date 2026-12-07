//! Immersive `ytm-rs`-style full-stage Now Playing overlay:
//! hides the search bar, sits directly over the full-strength Kawarp blurred cover
//! backdrop with large shadowed album art + metadata on the left and a sleek
//! scrollable Up Next queue panel on the right.

use egui::{pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Rect, Sense, Ui, Vec2};

use crate::artwork::ArtworkCache;
use crate::audio::{SleepMode, SleepStatus, SLEEP_PRESETS_MIN};
use crate::i18n::{
    sleep_countdown_short, sleep_preset_min_label, sleep_status_banner, tr,
    view_artist_profile_tip, Language,
};
use crate::models::{NowPlayingPane, StreamQuality, Track};
use crate::ui::icons::{
    paint_heart, paint_lucide, LUCIDE_CHEVRON_DOWN, LUCIDE_COPY, LUCIDE_SHUFFLE, LUCIDE_TIMER,
    LUCIDE_TRASH,
};
use crate::ui::lyrics_view::{render_lyrics_pane, LyricsViewState};
use crate::ui::theme::{
    anim_bool, bold, ease_out_cubic, glass, lerp_color, regular, semibold, with_alpha,
    AMBER_PREVIEW, GREEN_GO, text_muted, text_primary, text_secondary,
};
use crate::ui::titlebar::{drag_area, right_controls_width, TITLEBAR_HEIGHT};
use crate::ui::widgets::{
    chip_toggle, paint_artwork_hero, paint_liquid_glass_card, quality_pill, soft_shadow,
};

pub struct NowPlayingProps<'a> {
    pub artwork: &'a mut ArtworkCache,
    pub current_track: Option<&'a Track>,
    pub current_quality: Option<StreamQuality>,
    pub is_playing: bool,
    pub queue: &'a [Track],
    pub queue_index: Option<usize>,
    pub compact_rows: bool,
    pub accent: Color32,
    pub time: f64,
    pub slide_t: f32,
    pub frameless: bool,
    pub lang: Language,
    /// [discover] Waveform seek bar state for the current track.
    pub discover: &'a mut crate::ui::discover::DiscoverState,
    // [audio]
    pub pane: &'a mut NowPlayingPane,
    pub lyrics: &'a LyricsViewState,
    pub position_secs: f64,
    pub sleep_status: Option<SleepStatus>,
}

#[derive(Default)]
pub struct NowPlayingAction {
    pub close: bool,
    pub toggle_like: Option<(u64, bool)>,
    pub copy_link: Option<String>,
    pub play_queue_index: Option<usize>,
    pub remove_queue_index: Option<usize>,
    pub shuffle_queue: bool,
    pub clear_queue: bool,
    pub open_artist: Option<u64>,
    // [audio]
    pub seek_secs: Option<f64>,
    pub retry_lyrics: bool,
    pub set_sleep_timer: Option<Option<SleepMode>>,
}

/// Shared Sleep Timer popover menu (`15m`, `30m`, `45m`, `60m`, `End of track`, `Cancel`).
pub fn render_sleep_popup(
    toggle_resp: &egui::Response,
    sleep_status: Option<SleepStatus>,
    lang: Language,
) -> Option<Option<SleepMode>> {
    let mut chosen = None;
    let s = tr(lang);
    egui::Popup::from_toggle_button_response(toggle_resp)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            ui.set_min_width(172.0);
            ui.label(
                egui::RichText::new(s.sleep_timer_title)
                    .font(semibold(12.5))
                    .color(text_primary()),
            );
            if let Some(st) = sleep_status {
                let banner = sleep_status_banner(
                    lang,
                    st.remaining_secs,
                    st.mode == SleepMode::EndOfTrack,
                );
                ui.label(
                    egui::RichText::new(banner)
                        .font(regular(11.0))
                        .color(GREEN_GO),
                );
            }
            ui.add_space(4.0);
            for mins in SLEEP_PRESETS_MIN {
                let active = sleep_status.is_some_and(|st| st.mode == SleepMode::Minutes(mins));
                let lbl = sleep_preset_min_label(lang, mins);
                if ui.selectable_label(active, lbl).clicked() {
                    chosen = Some(Some(SleepMode::Minutes(mins)));
                }
            }
            let eot_active = sleep_status.is_some_and(|st| st.mode == SleepMode::EndOfTrack);
            if ui
                .selectable_label(eot_active, s.sleep_end_of_track)
                .clicked()
            {
                chosen = Some(Some(SleepMode::EndOfTrack));
            }
            if sleep_status.is_some() {
                ui.separator();
                if ui.selectable_label(false, s.sleep_cancel).clicked() {
                    chosen = Some(None);
                }
            }
        });
    chosen
}

/// Compact 3-way view mode used when Now Playing is narrower than two columns (`content.width() < 760px`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompactNowPlayingTab {
    #[default]
    Cover,
    UpNext,
    Lyrics,
}

impl CompactNowPlayingTab {
    #[inline]
    pub const fn cover_label(lang: Language) -> &'static str {
        match lang {
            Language::English => "Cover",
            Language::Vietnamese => "Ảnh bìa",
            Language::Chinese => "封面",
        }
    }

    /// Maps compact tab selection onto `NowPlayingPane` so `MotlyApp` automatically
    /// triggers LRCLIB synced-lyrics lookup as soon as `Lyrics` is opened on narrow screens.
    #[inline]
    pub const fn mapped_pane(self) -> NowPlayingPane {
        match self {
            Self::Cover | Self::UpNext => NowPlayingPane::UpNext,
            Self::Lyrics => NowPlayingPane::Lyrics,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NowPlayingHeroMetrics {
    #[cfg_attr(not(test), allow(dead_code))]
    pub base_art: f32,
    pub art_side: f32,
    pub top_gap: f32,
    pub after_art_gap: f32,
    pub title_font_px: f32,
    pub after_title_gap: f32,
    pub artist_font_px: f32,
    pub after_artist_gap: f32,
    pub btn_size: f32,
    pub compact_vertical: bool,
}

/// Computes hero cover size (`108..=356px`) and vertical spacing inside `left_rect`
/// so Title, Artist, Quality Pill, and Like / Copy / Sleep buttons never clip at `H = 440..540px`.
pub fn compute_now_playing_hero_metrics(
    left_rect: Rect,
    play_scale_t: f32,
) -> NowPlayingHeroMetrics {
    let compact_vertical = left_rect.height() < 360.0;
    let base_art = (left_rect.width() - 40.0)
        .min(left_rect.height() - 150.0)
        .clamp(108.0, 356.0);
    let art_side = base_art * (0.95 + 0.05 * play_scale_t);
    let top_gap = if compact_vertical {
        ((left_rect.height() - art_side - 116.0) * 0.25).clamp(2.0, 10.0)
    } else {
        ((left_rect.height() - art_side - 140.0) * 0.35).max(8.0)
    };
    NowPlayingHeroMetrics {
        base_art,
        art_side,
        top_gap,
        after_art_gap: if compact_vertical { 8.0 } else { 22.0 },
        title_font_px: if compact_vertical { 16.5 } else { 21.0 },
        after_title_gap: if compact_vertical { 2.0 } else { 4.0 },
        artist_font_px: if compact_vertical { 13.0 } else { 14.5 },
        after_artist_gap: if compact_vertical { 6.0 } else { 14.0 },
        btn_size: if compact_vertical { 30.0 } else { 34.0 },
        compact_vertical,
    }
}

pub fn render_now_playing(ui: &mut Ui, props: NowPlayingProps<'_>) -> NowPlayingAction {
    let mut action = NowPlayingAction::default();
    let s = tr(props.lang);
    let slide_offset = (1.0 - props.slide_t.clamp(0.0, 1.0)) * 30.0;
    let area = ui.max_rect().translate(vec2(0.0, slide_offset));

    // Top drag strip for frameless window
    drag_area(
        ui,
        Rect::from_min_size(ui.max_rect().min, vec2(area.width(), TITLEBAR_HEIGHT)),
        "now_playing",
        props.frameless,
    );

    // ── Header Bar (Close Chevron + Track Context / Compact 3-Way Switcher) ──
    let short_stage = area.height() < 420.0;
    let top_pad = if short_stage { 8.0 } else { 12.0 };
    let header_h = if short_stage { 34.0 } else { 36.0 };
    let right_reserve = right_controls_width(props.frameless) + 12.0;
    let header_left = area.left() + if area.width() < 700.0 { 16.0 } else { 20.0 };
    let header_rect = Rect::from_min_size(
        pos2(header_left, area.top() + top_pad),
        vec2(
            (area.right() - header_left - right_reserve).max(160.0),
            header_h,
        ),
    );
    let close_rect = Rect::from_min_size(header_rect.min, Vec2::splat(34.0));
    let close_resp = ui
        .interact(close_rect, Id::new("motly_np_close"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(s.close_now_playing_esc_tip);
    let ch = anim_bool(ui.ctx(), close_resp.id.with("h"), close_resp.hovered(), 0.14);
    ui.painter()
        .circle_filled(close_rect.center(), 17.0, glass(0.08 + 0.08 * ch));
    paint_lucide(
        ui.ctx(),
        ui.painter(),
        LUCIDE_CHEVRON_DOWN,
        close_rect.center(),
        18.0,
        lerp_color(text_secondary(), Color32::WHITE, ch),
    );
    if close_resp.clicked() {
        action.close = true;
    }

    let h_pad = if area.width() < 700.0 { 18.0 } else { 36.0 };
    let v_pad = if short_stage { 8.0 } else { 20.0 };
    let raw_content = Rect::from_min_max(
        pos2(area.left() + h_pad, header_rect.bottom() + v_pad),
        pos2(area.right() - h_pad, area.bottom() - v_pad),
    );
    // [discover] Reserve a full-width SoundCloud-style waveform seek band under both columns.
    let (content, wave_rect) = crate::ui::waveform::split_now_playing_stage(raw_content);
    let wide = content.width() >= 760.0;

    let compact_tab_id = Id::new("motly_np_compact_tab");
    let mut compact_tab = ui
        .ctx()
        .data(|d| d.get_temp::<CompactNowPlayingTab>(compact_tab_id))
        .unwrap_or(match *props.pane {
            NowPlayingPane::Lyrics => CompactNowPlayingTab::Lyrics,
            NowPlayingPane::UpNext => CompactNowPlayingTab::Cover,
        });

    if props.current_track.is_none() || wide {
        ui.painter().text(
            pos2(close_rect.right() + 12.0, close_rect.center().y),
            Align2::LEFT_CENTER,
            s.now_playing_upper,
            semibold(11.5),
            text_muted(),
        );
    } else {
        let show_upper_label = header_rect.width() >= 450.0;
        let chips_left = if show_upper_label {
            let g = ui.painter().layout_no_wrap(
                s.now_playing_upper.to_string(),
                semibold(11.5),
                text_muted(),
            );
            let txt_x = close_rect.right() + 12.0;
            let right_after_txt = txt_x + g.size().x + 14.0;
            ui.painter().galley(
                pos2(txt_x, close_rect.center().y - g.size().y * 0.5),
                g,
                text_muted(),
            );
            right_after_txt
        } else {
            close_rect.right() + 10.0
        };

        let chips_rect = Rect::from_min_max(
            pos2(chips_left, header_rect.top()),
            pos2(header_rect.right().max(chips_left + 80.0), header_rect.bottom()),
        );
        let mut hui = ui.new_child(egui::UiBuilder::new().max_rect(chips_rect));
        hui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let cover_lbl = CompactNowPlayingTab::cover_label(props.lang);
            if chip_toggle(
                ui,
                cover_lbl,
                compact_tab == CompactNowPlayingTab::Cover,
                props.accent,
            )
            .clicked()
            {
                compact_tab = CompactNowPlayingTab::Cover;
                *props.pane = compact_tab.mapped_pane();
            }

            let up_next_lbl = if chips_rect.width() >= 270.0 {
                format!("{} · {}", s.up_next, props.queue.len())
            } else {
                s.up_next.to_string()
            };
            if chip_toggle(
                ui,
                &up_next_lbl,
                compact_tab == CompactNowPlayingTab::UpNext,
                props.accent,
            )
            .clicked()
            {
                compact_tab = CompactNowPlayingTab::UpNext;
                *props.pane = compact_tab.mapped_pane();
            }

            if chip_toggle(
                ui,
                s.lyrics_tab,
                compact_tab == CompactNowPlayingTab::Lyrics,
                props.accent,
            )
            .clicked()
            {
                compact_tab = CompactNowPlayingTab::Lyrics;
                *props.pane = compact_tab.mapped_pane();
            }
        });
        ui.ctx()
            .data_mut(|d| d.insert_temp(compact_tab_id, compact_tab));
    }

    let Some(track) = props.current_track else {
        ui.add_space(if short_stage { 64.0 } else { 120.0 });
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new(s.nothing_playing)
                    .font(semibold(18.0))
                    .color(text_primary()),
            );
        });
        return action;
    };

    // ── Immersive Stage (Two-Column >= 760px, Single-Column Switcher < 760px) ─
    if wide || compact_tab == CompactNowPlayingTab::Cover {
        let left_w = if wide {
            (content.width() * 0.48).clamp(300.0, 460.0)
        } else {
            content.width()
        };
        let left_rect = Rect::from_min_size(content.min, vec2(left_w, content.height()));
        let mut left_ui = ui.new_child(egui::UiBuilder::new().max_rect(left_rect));
        left_ui.set_clip_rect(left_rect.expand(24.0));
        left_ui.vertical_centered(|ui| {
            // Subtle pause/play artwork scale breathing (soundcloud_mod .np-cover.is-paused)
            let play_scale_t = ease_out_cubic(anim_bool(
                ui.ctx(),
                Id::new("motly_np_art_breathe"),
                props.is_playing,
                0.30,
            ));
            let hm = compute_now_playing_hero_metrics(left_rect, play_scale_t);
            ui.add_space(hm.top_gap);

            let corner_r = if hm.compact_vertical { 15.0 } else { 20.0 };
            let (art_rect, _) = ui.allocate_exact_size(Vec2::splat(hm.art_side), Sense::hover());
            soft_shadow(
                ui.painter(),
                art_rect,
                corner_r,
                if hm.compact_vertical { 22.0 } else { 34.0 },
                0.56,
            );
            paint_artwork_hero(
                ui,
                props.artwork,
                track.artwork_url.as_deref(),
                art_rect,
                corner_r,
            );

            ui.add_space(hm.after_art_gap);
            let title_rich = egui::RichText::new(&track.title)
                .font(bold(hm.title_font_px))
                .color(text_primary());
            if left_rect.height() < 310.0 {
                ui.add(egui::Label::new(title_rich).truncate());
            } else {
                ui.add(egui::Label::new(title_rich).wrap());
            }
            ui.add_space(hm.after_title_gap);

            if let Some(aid) = track.artist_id.filter(|&id| id > 0) {
                let artist_lbl = egui::Label::new(
                    egui::RichText::new(&track.artist)
                        .font(regular(hm.artist_font_px))
                        .color(text_secondary()),
                )
                .truncate()
                .sense(Sense::click());
                let resp = ui
                    .add(artist_lbl)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(view_artist_profile_tip(props.lang, &track.artist));
                if resp.hovered() {
                    ui.painter().line_segment(
                        [
                            pos2(resp.rect.left(), resp.rect.bottom() - 1.0),
                            pos2(resp.rect.right(), resp.rect.bottom() - 1.0),
                        ],
                        egui::Stroke::new(1.0_f32, with_alpha(props.accent, 0.8)),
                    );
                }
                if resp.clicked() {
                    action.open_artist = Some(aid);
                }
            } else {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&track.artist)
                            .font(regular(hm.artist_font_px))
                            .color(text_secondary()),
                    )
                    .truncate(),
                );
            }

            ui.add_space(hm.after_artist_gap);
            ui.horizontal(|ui| {
                let btn_sz = hm.btn_size;
                let btn_r = btn_sz * 0.5;
                let sp_x = ui.spacing().item_spacing.x;
                let pill_w = if let Some(q) = props.current_quality {
                    if q.is_preview() {
                        92.0
                    } else {
                        66.0
                    }
                } else if track.is_go_plus {
                    48.0
                } else {
                    0.0
                };
                let sleep_w = if props.sleep_status.is_some() {
                    72.0
                } else {
                    btn_sz
                };
                let mut items = 2usize; // Like + Sleep
                let mut group_w = btn_sz + sleep_w;
                if pill_w > 0.0 {
                    items += 1;
                    group_w += pill_w;
                }
                if track.permalink_url.is_some() {
                    items += 1;
                    group_w += btn_sz;
                }
                group_w += (items.saturating_sub(1) as f32) * sp_x;
                let pad = ((ui.available_width() - group_w) * 0.5).max(0.0);
                if pad > 0.5 {
                    ui.add_space(pad);
                }

                // Quality / Preview / Go+ pill
                if let Some(q) = props.current_quality {
                    let (qr, qresp) = ui.allocate_exact_size(vec2(pill_w, 26.0), Sense::hover());
                    quality_pill(ui.painter(), pos2(qr.left(), qr.center().y), q, props.accent);
                    if q.is_preview() {
                        qresp.on_hover_text(s.preview_badge_tip);
                    }
                } else if track.is_go_plus {
                    let (qr, _) = ui.allocate_exact_size(vec2(48.0, 26.0), Sense::hover());
                    ui.painter()
                        .rect_filled(qr, CornerRadius::same(6), with_alpha(GREEN_GO, 0.16));
                    ui.painter().text(
                        qr.center(),
                        Align2::CENTER_CENTER,
                        "GO+",
                        bold(10.0),
                        GREEN_GO,
                    );
                }

                // Like action button
                let (lr, lresp) = ui.allocate_exact_size(Vec2::splat(btn_sz), Sense::click());
                let lresp = lresp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if track.liked {
                        s.unlike_track_tip
                    } else {
                        s.like_track_tip
                    });
                let lh = anim_bool(ui.ctx(), lresp.id.with("h"), lresp.hovered(), 0.14);
                ui.painter()
                    .circle_filled(lr.center(), btn_r, glass(0.08 + 0.08 * lh));
                paint_heart(
                    ui.ctx(),
                    ui.painter(),
                    lr.center(),
                    if hm.compact_vertical { 14.5 } else { 16.0 },
                    track.liked,
                    if track.liked {
                        props.accent
                    } else {
                        lerp_color(text_secondary(), Color32::WHITE, lh)
                    },
                );
                if lresp.clicked() {
                    action.toggle_like = Some((track.id, !track.liked));
                }

                // Copy link button
                if let Some(ref url) = track.permalink_url {
                    let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(btn_sz), Sense::click());
                    let cresp = cresp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(s.copy_sc_link_tip);
                    let ch = anim_bool(ui.ctx(), cresp.id.with("h"), cresp.hovered(), 0.14);
                    ui.painter()
                        .circle_filled(cr.center(), btn_r, glass(0.08 + 0.08 * ch));
                    paint_lucide(
                        ui.ctx(),
                        ui.painter(),
                        LUCIDE_COPY,
                        cr.center(),
                        if hm.compact_vertical { 14.0 } else { 15.5 },
                        lerp_color(text_secondary(), Color32::WHITE, ch),
                    );
                    if cresp.clicked() {
                        action.copy_link = Some(url.clone());
                    }
                }

                // [audio] Sleep Timer button / live countdown pill
                let (slr, slresp) =
                    ui.allocate_exact_size(vec2(sleep_w, btn_sz), Sense::click());
                let sl_tip = if let Some(st) = props.sleep_status {
                    sleep_status_banner(
                        props.lang,
                        st.remaining_secs,
                        st.mode == SleepMode::EndOfTrack,
                    )
                } else {
                    s.sleep_timer_title.to_string()
                };
                let slresp = slresp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(sl_tip);
                let slh = anim_bool(ui.ctx(), slresp.id.with("h"), slresp.hovered(), 0.14);
                if let Some(st) = props.sleep_status {
                    ui.painter().rect_filled(
                        slr,
                        CornerRadius::same(btn_r.round() as u8),
                        with_alpha(props.accent, 0.22 + 0.08 * slh),
                    );
                    paint_lucide(
                        ui.ctx(),
                        ui.painter(),
                        LUCIDE_TIMER,
                        pos2(slr.left() + 14.0, slr.center().y),
                        13.5,
                        props.accent,
                    );
                    let cd = sleep_countdown_short(
                        props.lang,
                        st.remaining_secs,
                        st.mode == SleepMode::EndOfTrack,
                    );
                    ui.painter().text(
                        pos2(slr.left() + 26.0, slr.center().y),
                        Align2::LEFT_CENTER,
                        cd,
                        semibold(11.5),
                        text_primary(),
                    );
                } else {
                    ui.painter()
                        .circle_filled(slr.center(), btn_r, glass(0.08 + 0.08 * slh));
                    paint_lucide(
                        ui.ctx(),
                        ui.painter(),
                        LUCIDE_TIMER,
                        slr.center(),
                        if hm.compact_vertical { 14.0 } else { 15.5 },
                        lerp_color(text_secondary(), Color32::WHITE, slh),
                    );
                }
                if let Some(choice) = render_sleep_popup(&slresp, props.sleep_status, props.lang) {
                    action.set_sleep_timer = Some(choice);
                }
            });

            if props.current_quality.is_some_and(StreamQuality::is_preview) {
                ui.add_space(if hm.compact_vertical { 4.0 } else { 10.0 });
                let note = egui::Label::new(
                    egui::RichText::new(s.preview_now_playing_note)
                        .font(semibold(if hm.compact_vertical { 10.5 } else { 11.5 }))
                        .color(AMBER_PREVIEW),
                );
                if hm.compact_vertical {
                    ui.add(note.truncate());
                } else {
                    ui.add(note.wrap());
                }
            }
        });
    }

    // ── Up Next / Synced Lyrics Liquid Glass Panel ───────────────────────────
    let side_card_mode: Option<(Rect, NowPlayingPane, bool)> = if wide {
        let left_w = (content.width() * 0.48).clamp(300.0, 460.0);
        let right_rect = Rect::from_min_max(
            pos2(content.left() + left_w + 28.0, content.top()),
            content.max,
        );
        Some((right_rect, *props.pane, true))
    } else {
        match compact_tab {
            CompactNowPlayingTab::Cover => None,
            CompactNowPlayingTab::UpNext => Some((content, NowPlayingPane::UpNext, false)),
            CompactNowPlayingTab::Lyrics => Some((content, NowPlayingPane::Lyrics, false)),
        }
    };

    if let Some((panel_rect, active_pane, show_pane_chips)) = side_card_mode {
        // Lyrics mode is intentionally borderless and fully transparent; Up Next keeps its glass card.
        if active_pane != NowPlayingPane::Lyrics {
            paint_liquid_glass_card(ui.painter(), panel_rect, 16, 0.15, None);
        }

        let inner = panel_rect.shrink2(vec2(
            if panel_rect.width() < 420.0 { 12.0 } else { 16.0 },
            if panel_rect.height() < 320.0 { 10.0 } else { 14.0 },
        ));
        let mut rui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        rui.horizontal(|ui| {
            let up_next_lbl = format!("{}  ·  {}", s.up_next, props.queue.len());
            if show_pane_chips {
                // [audio] `Up Next | Lyrics` right-column switcher
                if chip_toggle(
                    ui,
                    &up_next_lbl,
                    *props.pane == NowPlayingPane::UpNext,
                    props.accent,
                )
                .clicked()
                {
                    *props.pane = NowPlayingPane::UpNext;
                }
                if chip_toggle(
                    ui,
                    s.lyrics_tab,
                    *props.pane == NowPlayingPane::Lyrics,
                    props.accent,
                )
                .clicked()
                {
                    *props.pane = NowPlayingPane::Lyrics;
                }
            } else {
                let heading = if active_pane == NowPlayingPane::Lyrics {
                    s.lyrics_tab
                } else {
                    up_next_lbl.as_str()
                };
                ui.label(
                    egui::RichText::new(heading)
                        .font(semibold(13.5))
                        .color(text_primary()),
                );
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if active_pane == NowPlayingPane::Lyrics {
                    if let Some(badge) = props.lyrics.badge_kind(props.lang) {
                        egui::Frame::NONE
                            .fill(with_alpha(props.accent, 0.15))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(egui::Margin::symmetric(7, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(badge)
                                        .font(semibold(10.0))
                                        .color(props.accent),
                                );
                            });
                    }
                    return;
                }
                let (tr_r, tresp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                let tresp = tresp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(s.clear_queue_tip);
                let th = anim_bool(ui.ctx(), tresp.id.with("h"), tresp.hovered(), 0.12);
                if th > 0.01 {
                    ui.painter().circle_filled(tr_r.center(), 14.0, glass(0.10 * th));
                }
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_TRASH,
                    tr_r.center(),
                    14.5,
                    lerp_color(text_secondary(), Color32::WHITE, th),
                );
                if tresp.clicked() {
                    action.clear_queue = true;
                }

                ui.add_space(4.0);
                let (sr, sresp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                let sresp = sresp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(s.shuffle_upcoming_tip);
                let sh = anim_bool(ui.ctx(), sresp.id.with("h"), sresp.hovered(), 0.12);
                if sh > 0.01 {
                    ui.painter().circle_filled(sr.center(), 14.0, glass(0.10 * sh));
                }
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_SHUFFLE,
                    sr.center(),
                    14.5,
                    lerp_color(text_secondary(), Color32::WHITE, sh),
                );
                if sresp.clicked() {
                    action.shuffle_queue = true;
                }
                // [library] Add current track to playlist / download for offline.
                crate::ui::playlist_picker::now_playing_header_buttons(
                    ui,
                    Some(track),
                    props.accent,
                    props.lang,
                );
            });
        });
        rui.add_space(6.0);
        let (hdr_div, _) =
            rui.allocate_exact_size(vec2(rui.available_width(), 1.0), Sense::hover());
        if active_pane != NowPlayingPane::Lyrics {
            rui.painter().rect_filled(hdr_div, 0.0, glass(0.065));
        }

        if active_pane == NowPlayingPane::Lyrics {
            rui.add_space(8.0);
            let l_act = render_lyrics_pane(
                &mut rui,
                track.id,
                props.lyrics,
                props.position_secs,
                props.accent,
                props.time,
                props.lang,
            );
            if let Some(secs) = l_act.seek_secs {
                action.seek_secs = Some(secs);
            }
            if l_act.retry {
                action.retry_lyrics = true;
            }
        } else {
            // [library] Drag-and-drop reorderable Up Next list.
            if props.queue.len() > 1 && panel_rect.height() >= 260.0 {
                rui.add_space(2.0);
                rui.label(
                    egui::RichText::new(crate::library::strings::lib_tr(props.lang).queue_drag_hint)
                        .font(regular(11.0))
                        .color(text_muted()),
                );
            }
            rui.add_space(6.0);
            let q_act = crate::ui::playlist_picker::render_reorderable_queue_list(
                &mut rui,
                "motly_np_queue",
                props.queue,
                props.queue_index,
                props.is_playing,
                props.compact_rows || panel_rect.height() < 300.0,
                props.artwork,
                props.accent,
                props.time,
                props.lang,
            );
            action.play_queue_index = q_act.play_index;
            if q_act.toggle_like.is_some() {
                action.toggle_like = q_act.toggle_like;
            }
            action.remove_queue_index = q_act.remove_index;
            if let Some(aid) = q_act.open_artist {
                action.open_artist = Some(aid);
            }
        }
    }

    // [discover] Waveform seek bar (click / drag to seek; flat fallback without waveform).
    crate::ui::waveform::render_waveform_seek(ui, wave_rect, props.discover, props.accent);

    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hero_art_clamps_down_to_108px_and_fits_controls_at_440px_height() {
        // At 640x440 window: CentralPanel is 620x334, np_rect is 612x330,
        // header takes 42px + 16px vertical pad => left_rect height ~272px (or ~242px worst-case).
        for &stage_h in &[242.0_f32, 272.0, 320.0] {
            let left_rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(576.0, stage_h));
            let hm = compute_now_playing_hero_metrics(left_rect, 1.0);
            assert!(hm.compact_vertical);
            assert!((108.0..=356.0).contains(&hm.base_art));

            // Estimated stack: top_gap + art_side + after_art + title(22) + after_title
            // + artist(18) + after_artist + buttons(btn_size).
            let total_stack = hm.top_gap
                + hm.art_side
                + hm.after_art_gap
                + 22.0
                + hm.after_title_gap
                + 18.0
                + hm.after_artist_gap
                + hm.btn_size;
            assert!(
                total_stack <= stage_h,
                "Hero stack ({total_stack}) overflowed left_rect height ({stage_h})"
            );
        }

        // Very short synthetic rect clamps base_art cleanly to 108px minimum.
        let tiny = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 220.0));
        let hm_tiny = compute_now_playing_hero_metrics(tiny, 1.0);
        assert_eq!(hm_tiny.base_art, 108.0);

        // Tall 1080p stage clamps base_art at 356px maximum.
        let tall = Rect::from_min_size(pos2(0.0, 0.0), vec2(460.0, 720.0));
        let hm_tall = compute_now_playing_hero_metrics(tall, 1.0);
        assert_eq!(hm_tall.base_art, 356.0);
        assert!(!hm_tall.compact_vertical);
    }

    #[test]
    fn compact_now_playing_tab_syncs_lyrics_pane_on_narrow_screens() {
        assert_eq!(
            CompactNowPlayingTab::Cover.mapped_pane(),
            NowPlayingPane::UpNext
        );
        assert_eq!(
            CompactNowPlayingTab::UpNext.mapped_pane(),
            NowPlayingPane::UpNext
        );
        assert_eq!(
            CompactNowPlayingTab::Lyrics.mapped_pane(),
            NowPlayingPane::Lyrics
        );
        assert_eq!(CompactNowPlayingTab::cover_label(Language::English), "Cover");
        assert_eq!(
            CompactNowPlayingTab::cover_label(Language::Vietnamese),
            "Ảnh bìa"
        );
    }
}
