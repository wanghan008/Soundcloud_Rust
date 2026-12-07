//! Interactive synced LRC & plain lyrics pane rendered inside the Now Playing right stage.
//!
//! Features:
//! - Live active-line highlight with subtle Liquid Glass accent glow
//! - Automatic smooth scroll-to-center whenever the active lyric line advances
//! - Click any timestamped lyric line to seek directly to that verse
//! - Graceful plain-lyrics, instrumental, loading, and retry states

use std::sync::Arc;

use egui::{
    text::{LayoutJob, TextFormat}, vec2, Color32, CursorIcon, Id, Margin, Rect, ScrollArea, Sense, Ui, Vec2,
};

use crate::api::lyrics::{active_lyric_index, LyricLine, LyricsPayload};
use crate::i18n::{tr, Language};
use crate::ui::theme::{
    anim_bool, bold, ease_out_cubic, format_duration_secs, regular, semibold, ERROR_RED, text_muted,
    text_primary, text_secondary,
};
use crate::ui::widgets::{paint_spinner, pill_button};

/// UI state for the currently playing track's lyrics.
#[derive(Debug, Clone, Default)]
pub enum LyricsViewState {
    #[default]
    Idle,
    Loading {
        track_id: u64,
    },
    Loaded {
        track_id: u64,
        payload: LyricsPayload,
    },
    Failed {
        track_id: u64,
        error: String,
    },
}

impl LyricsViewState {
    pub fn track_id(&self) -> Option<u64> {
        match self {
            Self::Idle => None,
            Self::Loading { track_id }
            | Self::Loaded { track_id, .. }
            | Self::Failed { track_id, .. } => Some(*track_id),
        }
    }

    pub fn badge_kind(&self, lang: Language) -> Option<&'static str> {
        let s = tr(lang);
        match self {
            Self::Loaded {
                payload: LyricsPayload::Synced(_),
                ..
            } => Some(s.lyrics_synced_badge),
            Self::Loaded {
                payload: LyricsPayload::Plain(_),
                ..
            } => Some(s.lyrics_plain_badge),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct LyricsViewAction {
    pub seek_secs: Option<f64>,
    pub retry: bool,
}

pub fn render_lyrics_pane(
    ui: &mut Ui,
    track_id: u64,
    state: &LyricsViewState,
    position_secs: f64,
    accent: Color32,
    time: f64,
    lang: Language,
) -> LyricsViewAction {
    let mut action = LyricsViewAction::default();
    let s = tr(lang);

    match state {
        LyricsViewState::Idle | LyricsViewState::Loading { .. } => {
            ui.add_space(72.0);
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                paint_spinner(ui.painter(), r.center(), 12.0, time, accent);
                ui.add_space(12.0);
                ui.label(
                    egui::RichText::new(s.lyrics_loading)
                        .font(regular(13.5))
                        .color(text_secondary()),
                );
            });
        }
        LyricsViewState::Failed { error, .. } => {
            ui.add_space(64.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    egui::RichText::new(s.lyrics_empty_title)
                        .font(semibold(16.0))
                        .color(text_primary()),
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(error)
                        .font(regular(12.5))
                        .color(ERROR_RED),
                );
                ui.add_space(14.0);
                if pill_button(ui, s.retry_btn, false, accent).clicked() {
                    action.retry = true;
                }
            });
        }
        LyricsViewState::Loaded { payload, .. } => match payload {
            LyricsPayload::NotFound => {
                ui.add_space(72.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new(s.lyrics_empty_title)
                            .font(semibold(16.0))
                            .color(text_primary()),
                    );
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(s.lyrics_empty_sub)
                                .font(regular(13.0))
                                .color(text_secondary()),
                        )
                        .wrap(),
                    );
                });
            }
            LyricsPayload::Instrumental => {
                ui.add_space(84.0);
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new("♪").font(bold(28.0)).color(accent));
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(s.lyrics_instrumental)
                            .font(semibold(15.5))
                            .color(text_primary()),
                    );
                });
            }
            LyricsPayload::Plain(lines) => {
                render_plain_lines(ui, track_id, lines);
            }
            LyricsPayload::Synced(lines) => {
                render_synced_lines(
                    ui,
                    track_id,
                    lines,
                    position_secs,
                    accent,
                    s.lyrics_seek_tip,
                    &mut action,
                );
            }
        },
    }

    action
}

#[derive(Clone)]
struct LyricsHeightCache {
    track_id: u64,
    width_key: i32,
    len: usize,
    heights: Arc<[f32]>,
}

fn render_plain_lines(ui: &mut Ui, track_id: u64, lines: &[String]) {
    let cache_id = Id::new("motly_lyrics_plain_heights");
    ScrollArea::vertical()
        .id_salt(("motly_lyrics_plain", track_id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(8.0);
            let wrap_w = ui.available_width().max(120.0);
            let width_key = (wrap_w * 2.0).round() as i32;
            let cached: Option<Arc<[f32]>> = ui.ctx().data(|d| {
                d.get_temp::<LyricsHeightCache>(cache_id)
                    .filter(|c| {
                        c.track_id == track_id && c.width_key == width_key && c.len == lines.len()
                    })
                    .map(|c| c.heights)
            });
            let mut updated_heights: Option<Vec<f32>> = None;

            for (idx, line) in lines.iter().enumerate() {
                if line.is_empty() {
                    ui.add_space(12.0);
                    continue;
                }
                let known_h = cached
                    .as_ref()
                    .and_then(|h| h.get(idx))
                    .copied()
                    .unwrap_or(0.0);
                let est_h = if known_h > 0.0 { known_h } else { 22.0 };
                let est_rect = Rect::from_min_size(ui.cursor().min, vec2(wrap_w, est_h));
                if known_h > 0.0 && !ui.is_rect_visible(est_rect.expand2(vec2(0.0, 24.0))) {
                    let _ = ui.allocate_space(vec2(wrap_w, known_h));
                    ui.add_space(4.0);
                    continue;
                }

                let resp = ui.add(
                    egui::Label::new(
                        egui::RichText::new(line)
                            .font(regular(18.0))
                            .color(text_primary()),
                    )
                    .wrap(),
                );
                let measured_h = resp.rect.height();
                if (known_h - measured_h).abs() > 0.1 {
                    let vec = updated_heights.get_or_insert_with(|| match &cached {
                        Some(c) => c.to_vec(),
                        None => vec![0.0; lines.len()],
                    });
                    vec[idx] = measured_h;
                }
                ui.add_space(4.0);
            }

            if let Some(heights) = updated_heights {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(
                        cache_id,
                        LyricsHeightCache {
                            track_id,
                            width_key,
                            len: lines.len(),
                            heights: heights.into(),
                        },
                    );
                });
            }
            ui.add_space(24.0);
        });
}


/// Estimates karaoke progress for ordinary line-timestamp LRC files.
/// Each line fills over the interval until the next timestamp; the final line
/// uses a conservative four-second duration when no following timestamp exists.
fn lyric_line_progress(lines: &[LyricLine], index: usize, position_secs: f64) -> f32 {
    let Some(line) = lines.get(index) else { return 0.0; };
    if !position_secs.is_finite() || position_secs <= line.time_secs {
        return 0.0;
    }
    let next_time = lines.get(index + 1)
        .map(|next| next.time_secs)
        .filter(|next| *next > line.time_secs)
        .unwrap_or(line.time_secs + 4.0);
    ((position_secs - line.time_secs) / (next_time - line.time_secs))
        .clamp(0.0, 1.0) as f32
}

fn render_synced_lines(
    ui: &mut Ui,
    track_id: u64,
    lines: &[LyricLine],
    position_secs: f64,
    accent: Color32,
    seek_tip: &str,
    action: &mut LyricsViewAction,
) {
    let active_idx = active_lyric_index(lines, position_secs);
    let scroll_track_key = Id::new("motly_lyrics_last_active");
    let should_autoscroll = ui.ctx().data_mut(|d| {
        let prev = d.get_temp::<(u64, Option<usize>)>(scroll_track_key);
        let cur = (track_id, active_idx);
        if prev != Some(cur) {
            d.insert_temp(scroll_track_key, cur);
            active_idx.is_some()
        } else {
            false
        }
    });
    let height_cache_id = Id::new("motly_lyrics_synced_heights");

    ScrollArea::vertical()
        .id_salt(("motly_lyrics_synced", track_id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(12.0);
            let row_w = (ui.available_width() - 6.0).max(140.0);
            let width_key = (row_w * 2.0).round() as i32;
            let cached: Option<Arc<[f32]>> = ui.ctx().data(|d| {
                d.get_temp::<LyricsHeightCache>(height_cache_id)
                    .filter(|c| {
                        c.track_id == track_id && c.width_key == width_key && c.len == lines.len()
                    })
                    .map(|c| c.heights)
            });
            let mut updated_heights: Option<Vec<f32>> = None;

            for (idx, line) in lines.iter().enumerate() {
                let is_active = active_idx == Some(idx);
                let is_autoscroll_target = is_active && should_autoscroll;
                let known_h = cached
                    .as_ref()
                    .and_then(|h| h.get(idx))
                    .copied()
                    .unwrap_or(0.0);
                let est_h = if known_h > 0.0 { known_h } else { 58.0 };
                let est_rect = Rect::from_min_size(ui.cursor().min, vec2(row_w, est_h));

                if !is_active
                    && !is_autoscroll_target
                    && known_h > 0.0
                    && !ui.is_rect_visible(est_rect.expand2(vec2(0.0, 32.0)))
                {
                    let _ = ui.allocate_space(vec2(row_w, known_h));
                    ui.add_space(2.0);
                    continue;
                }

                let is_past = active_idx.is_some_and(|a| idx < a);
                let row_id = Id::new(("motly_lyric_line", track_id, idx));

                let font = if is_active { bold(26.0) } else { semibold(19.0) };
                let base_fg = if is_past {
                    accent.gamma_multiply(0.72)
                } else {
                    text_secondary()
                };
                let mut job = LayoutJob::default();
                if is_active {
                    let progress = lyric_line_progress(lines, idx, position_secs);
                    let chars: Vec<char> = line.text.chars().collect();
                    let completed = progress * chars.len() as f32;
                    for (char_idx, ch) in chars.iter().enumerate() {
                        let color = if (char_idx as f32) < completed.floor() {
                            accent
                        } else if (char_idx as f32) < completed.ceil() && completed.fract() > 0.0 {
                            crate::ui::theme::lerp_color(text_primary(), accent, completed.fract())
                        } else {
                            text_primary()
                        };
                        job.append(
                            &ch.to_string(),
                            0.0,
                            TextFormat { font_id: font.clone(), color, ..Default::default() },
                        );
                    }
                    // Keep the karaoke fill moving smoothly between audio position updates.
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
                } else {
                    job.append(
                        &line.text,
                        0.0,
                        TextFormat { font_id: font, color: base_fg, ..Default::default() },
                    );
                }

                // Frame::NONE is intentional: lyric rows must not draw a card, fill, or border.
                let frame_resp = egui::Frame::NONE
                    .inner_margin(Margin {
                        left: 14,
                        right: 12,
                        top: 11,
                        bottom: 11,
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(row_w - 26.0);
                        ui.set_max_width(row_w - 26.0);
                        ui.add(egui::Label::new(job).selectable(false).wrap())
                    });

                let rect = frame_resp.response.rect;
                if !is_active {
                    let measured_h = rect.height();
                    if (known_h - measured_h).abs() > 0.1 {
                        let vec = updated_heights.get_or_insert_with(|| match &cached {
                            Some(c) => c.to_vec(),
                            None => vec![0.0; lines.len()],
                        });
                        vec[idx] = measured_h;
                    }
                }

                if is_autoscroll_target {
                    ui.scroll_to_rect(rect, Some(egui::Align::Center));
                }

                if !ui.is_rect_visible(rect) {
                    ui.add_space(2.0);
                    continue;
                }

                let mut click_resp = ui
                    .interact(rect, row_id, Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                if click_resp.hovered() {
                    click_resp = click_resp.on_hover_text(format!(
                        "{}  ·  {}",
                        format_duration_secs(line.time_secs),
                        seek_tip
                    ));
                }

                let h = ease_out_cubic(anim_bool(
                    ui.ctx(),
                    row_id.with("h"),
                    click_resp.hovered(),
                    0.12,
                ));
                let a = ease_out_cubic(anim_bool(ui.ctx(), row_id.with("a"), is_active, 0.20));

                if click_resp.clicked() {
                    action.seek_secs = Some(line.time_secs);
                }
                ui.add_space(2.0);
            }

            if let Some(heights) = updated_heights {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(
                        height_cache_id,
                        LyricsHeightCache {
                            track_id,
                            width_key,
                            len: lines.len(),
                            heights: heights.into(),
                        },
                    );
                });
            }
            ui.add_space(36.0);
        });
}
