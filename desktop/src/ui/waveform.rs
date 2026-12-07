//! [discover] SoundCloud-style waveform seek bar for the Now Playing stage.
//!
//! Bars come from the current track's `waveform_url` JSON (kept in memory for the current
//! track only). The played part is painted in the accent color with a dimmer reflection;
//! click or drag to seek through the existing `MotlyApp::seek_to` path. When no waveform is
//! available it falls back to a flat rounded progress bar with the same interaction.

use egui::{pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Rect, Sense, Ui};

use crate::ui::discover::DiscoverState;
use crate::ui::theme::{
    anim_bool, ease_out_cubic, format_duration_secs, glass, regular, semibold, with_alpha,
    TEXT_MUTED, TEXT_SECONDARY,
};

const BAND_H: f32 = 74.0;
const BAND_GAP: f32 = 12.0;
const MIN_STAGE_H: f32 = 330.0;
const LABEL_H: f32 = 16.0;
const BAR_STRIDE: f32 = 3.0;
const BAR_W: f32 = 2.0;

/// Splits the Now Playing content rect into the existing two-column stage and a
/// full-width waveform band at the bottom. Small windows keep the full stage
/// (the player bar seek line stays available).
pub fn split_now_playing_stage(content: Rect) -> (Rect, Rect) {
    if content.height() < MIN_STAGE_H + BAND_H + BAND_GAP {
        return (content, Rect::NOTHING);
    }
    let band = Rect::from_min_max(pos2(content.left(), content.bottom() - BAND_H), content.max);
    let stage = Rect::from_min_max(content.min, pos2(content.right(), band.top() - BAND_GAP));
    (stage, band)
}

/// Fraction (0..=1) of the band width under the pointer x coordinate.
fn x_to_frac(x: f32, rect: Rect) -> f32 {
    ((x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0)
}

/// Paints the waveform (or flat fallback) seek bar and records seek intents in `state`.
pub fn render_waveform_seek(ui: &mut Ui, rect: Rect, state: &mut DiscoverState, accent: Color32) {
    if !rect.is_positive() {
        return;
    }
    let duration = state.wave_dur_secs.max(0.0);
    let seekable = state.wave_has_track && duration > 0.0;
    let bars_rect = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - LABEL_H));

    let resp = ui
        .interact(bars_rect, Id::new("motly_np_waveform"), Sense::click_and_drag())
        .on_hover_cursor(if seekable {
            CursorIcon::PointingHand
        } else {
            CursorIcon::Default
        });

    if seekable {
        let pointer_t = resp
            .interact_pointer_pos()
            .map(|p| f64::from(x_to_frac(p.x, bars_rect)) * duration);
        if resp.dragged() {
            if let Some(t) = pointer_t {
                state.wave_drag = Some(t);
            }
        }
        if resp.drag_stopped() {
            let target = pointer_t.or(state.wave_drag);
            state.wave_drag = None;
            if let Some(t) = target {
                state.pending_seek = Some(t);
            }
        } else if resp.clicked() {
            if let Some(t) = pointer_t {
                state.pending_seek = Some(t);
            }
        }
    } else {
        state.wave_drag = None;
    }

    let display_pos = state
        .wave_drag
        .unwrap_or(state.wave_pos_secs)
        .clamp(0.0, duration.max(1.0));
    let frac = if duration > 0.0 {
        (display_pos / duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let hover_frac = resp
        .hover_pos()
        .filter(|_| seekable)
        .map(|p| x_to_frac(p.x, bars_rect));

    let hover_t = ease_out_cubic(anim_bool(
        ui.ctx(),
        Id::new("motly_np_wave_h"),
        resp.hovered() || resp.dragged(),
        0.14,
    ));
    let grow = ease_out_cubic(anim_bool(
        ui.ctx(),
        Id::new("motly_np_wave_grow"),
        !state.wave_bars.is_empty(),
        0.45,
    ));
    let painter = ui.painter_at(rect.expand(4.0));

    if state.wave_bars.is_empty() || grow < 0.02 {
        // Flat fallback progress bar.
        let line_h = 4.0 + 2.0 * hover_t;
        let line = Rect::from_center_size(bars_rect.center(), vec2(bars_rect.width(), line_h));
        let cr = CornerRadius::same(3);
        painter.rect_filled(line, cr, glass(0.12));
        if frac > 0.0 {
            let filled = Rect::from_min_size(line.min, vec2(line.width() * frac, line_h));
            painter.rect_filled(filled, cr, accent);
        }
        if hover_t > 0.02 && seekable {
            let knob = pos2(line.left() + line.width() * frac, line.center().y);
            painter.circle_filled(knob, 8.0 * hover_t, with_alpha(accent, 0.3 * hover_t));
            painter.circle_filled(knob, 5.5 * hover_t, accent);
        }
    } else {
        let bars = &state.wave_bars;
        // [opt-07] Low-Spec mode: downsample waveform bars by 2× (~80-120 bars) and skip
        // bottom reflection quads to cut Now Playing vertex count by ~75% on weak iGPUs.
        let low_spec = crate::ui::widgets::low_spec_enabled();
        let bar_stride = if low_spec { BAR_STRIDE * 2.0 } else { BAR_STRIDE };
        let max_bars = if low_spec { 120 } else { 640 };
        let count = ((bars_rect.width() / bar_stride).floor() as usize).clamp(24, max_bars);
        let stride = bars_rect.width() / count as f32;
        let bar_w = (stride * 0.8).clamp(1.0, if low_spec { BAR_W * 2.0 } else { BAR_W });
        let baseline = if low_spec {
            bars_rect.bottom() - 2.0
        } else {
            bars_rect.top() + bars_rect.height() * 0.70
        };
        let up_max = baseline - bars_rect.top();
        let down_max = bars_rect.bottom() - baseline - 1.0;
        let (lo, hi) = match hover_frac {
            Some(h) => (h.min(frac), h.max(frac)),
            None => (frac, frac),
        };
        let unplayed = glass(0.30 + 0.08 * hover_t);
        let unplayed_reflect = glass(0.09);
        let played_reflect = with_alpha(accent, 0.28);
        let hover_col = with_alpha(accent, 0.55);
        let bar_cr = CornerRadius::same(1);

        for i in 0..count {
            let src = (i * bars.len() / count).min(bars.len() - 1);
            let v = bars[src].clamp(0.0, 1.0) * grow;
            let x_frac = (i as f32 + 0.5) / count as f32;
            let x = bars_rect.left() + i as f32 * stride;
            let (col, reflect) = if x_frac <= lo {
                (accent, played_reflect)
            } else if x_frac <= hi {
                (hover_col, with_alpha(accent, 0.18))
            } else {
                (unplayed, unplayed_reflect)
            };
            let up_h = (v * up_max).max(1.5);
            painter.rect_filled(
                Rect::from_min_max(pos2(x, baseline - up_h), pos2(x + bar_w, baseline)),
                bar_cr,
                col,
            );
            if !low_spec {
                let down_h = (v * down_max * 0.9).max(1.0);
                painter.rect_filled(
                    Rect::from_min_max(pos2(x, baseline + 1.0), pos2(x + bar_w, baseline + 1.0 + down_h)),
                    bar_cr,
                    reflect,
                );
            }
        }
    }

    // Elapsed / total timestamps under the band.
    if duration > 0.0 {
        crate::ui::widgets::paint_text_owned(
            &painter,
            pos2(rect.left(), rect.bottom()),
            Align2::LEFT_BOTTOM,
            format_duration_secs(display_pos),
            regular(11.5),
            TEXT_SECONDARY,
        );
        crate::ui::widgets::paint_text_owned(
            &painter,
            pos2(rect.right(), rect.bottom()),
            Align2::RIGHT_BOTTOM,
            format_duration_secs(duration),
            regular(11.5),
            TEXT_MUTED,
        );
    }

    // Hover time preview above the pointer.
    if let Some(h) = hover_frac {
        let label = format_duration_secs(f64::from(h) * duration);
        let x = (bars_rect.left() + bars_rect.width() * h).clamp(rect.left() + 44.0, rect.right() - 44.0);
        crate::ui::widgets::paint_text_owned(
            &painter,
            pos2(x, rect.bottom()),
            Align2::CENTER_BOTTOM,
            label,
            semibold(11.5),
            crate::ui::theme::text_primary(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_split_reserves_band_only_when_tall_enough() {
        let tall = Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 600.0));
        let (stage, band) = split_now_playing_stage(tall);
        assert!(band.is_positive());
        assert!((band.height() - BAND_H).abs() < 1e-3);
        assert!(stage.bottom() < band.top());
        assert!((stage.width() - 800.0).abs() < 1e-3);

        let short = Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 300.0));
        let (stage, band) = split_now_playing_stage(short);
        assert_eq!(stage, short);
        assert!(!band.is_positive());
    }

    #[test]
    fn pointer_fraction_is_clamped_to_band() {
        let r = Rect::from_min_max(pos2(100.0, 0.0), pos2(300.0, 10.0));
        assert_eq!(x_to_frac(50.0, r), 0.0);
        assert!((x_to_frac(200.0, r) - 0.5).abs() < 1e-6);
        assert_eq!(x_to_frac(400.0, r), 1.0);
    }
}
