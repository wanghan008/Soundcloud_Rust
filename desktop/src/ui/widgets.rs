//! True Liquid Glass (`soundcloud_mod`) UI primitives & micro-animations:
//! rounded specular glass panels with corner artwork refraction, frosted cards,
//! spring-responsive buttons/toggles, pills, equalizer bars, and rounded track rows.

use std::sync::atomic::{AtomicBool, Ordering};

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Mesh, Painter, Pos2, Rect,
    Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};

use crate::artwork::ArtworkCache;
use crate::i18n::{back_to_tip, playlist_subtitle, tracks_count, tr, view_artist_profile_tip, Language};
use crate::models::{Playlist, StreamQuality, Track};
use crate::ui::icons::{
    paint_heart, paint_lucide, paint_music_placeholder, paint_play, LUCIDE_PLUS, LUCIDE_X,
};
use crate::ui::theme::{
    anim_bool, bold, ease_out_cubic, format_duration_ms, glass, lerp_color, regular, semibold,
    shade, spring_scale, with_alpha, AMBER_PREVIEW, bg_base, GREEN_GO, text_muted, text_primary,
    text_secondary,
};

// [opt-07] Global Low-Spec / Potato PC flag synced from `AppConfig::low_spec`.
static LOW_SPEC_ENABLED: AtomicBool = AtomicBool::new(false);

#[inline]
pub fn set_low_spec_enabled(enabled: bool) {
    LOW_SPEC_ENABLED.store(enabled, Ordering::Relaxed);
}

#[inline]
pub fn low_spec_enabled() -> bool {
    LOW_SPEC_ENABLED.load(Ordering::Relaxed)
}

pub fn vgradient(painter: &Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    painter.add(Shape::mesh(mesh));
}

pub fn soft_shadow(painter: &Painter, rect: Rect, radius: f32, blur: f32, alpha: f32) {
    if alpha <= 0.005 || low_spec_enabled() {
        return;
    }
    let shadow = egui::epaint::Shadow {
        offset: [0, (blur * 0.24).round() as i8],
        blur: blur.clamp(2.0, 64.0) as u8,
        spread: 0,
        color: shade(alpha),
    };
    painter.add(shadow.as_shape(rect, CornerRadius::same(radius.round() as u8)));
}

/// Fills a 16-point stack buffer tracing the top `<= 48px` rounded-corner sheen band of `inner`
/// (`bottom_left -> top_left_arc(7) -> top_right_arc(7) -> bottom_right`) with zero heap allocs.
#[inline]
fn fill_top_sheen_band(inner: Rect, radius: f32, out: &mut [Pos2; 16]) -> f32 {
    let r_in = radius.clamp(0.0, inner.width().min(inner.height()) * 0.5);
    let band_h = (inner.height() - r_in).min(48.0);
    let r_top = r_in.min(band_h);
    const SEG: usize = 6;

    out[0] = pos2(inner.left(), inner.top() + band_h);
    let tl_c = pos2(inner.left() + r_top, inner.top() + r_top);
    for (i, slot) in out[1..=1 + SEG].iter_mut().enumerate() {
        let a = std::f32::consts::PI
            + std::f32::consts::FRAC_PI_2 * (i as f32 / SEG as f32);
        *slot = pos2(tl_c.x + a.cos() * r_top, tl_c.y + a.sin() * r_top);
    }
    let tr_c = pos2(inner.right() - r_top, inner.top() + r_top);
    for (i, slot) in out[8..=8 + SEG].iter_mut().enumerate() {
        let a = std::f32::consts::FRAC_PI_2 * 3.0
            + std::f32::consts::FRAC_PI_2 * (i as f32 / SEG as f32);
        *slot = pos2(tr_c.x + a.cos() * r_top, tr_c.y + a.sin() * r_top);
    }
    out[15] = pos2(inner.right(), inner.top() + band_h);
    band_h
}

/// Paints a rounded Liquid Glass translucent island (`soundcloud_mod` material):
/// - Soft drop shadow + subtle cover-color ambient halo
/// - Smoked translucent glass fill letting the moving cover-color backdrop glow through
/// - Exact-clipped top-left artwork corner refraction (`--lg-light`) + top specular sheen
/// - Crisp `1px` diagonal lit rim + bright top highlight chord
pub fn paint_liquid_glass_panel(
    painter: &Painter,
    rect: Rect,
    radius: u8,
    base_alpha: u8,
    art_tint: Color32,
    draw_shadow: bool,
) {
    let cr = CornerRadius::same(radius);
    let r = radius as f32;

    // [opt-07] Low-Spec fast path: single flat panel fill + 1px border (skips blur:24/32
    // multi-pass shadows and inner sheen mesh, cutting full-screen iGPU overdraw to ~1.2×).
    if low_spec_enabled() {
        painter.rect_filled(
            rect,
            cr,
            Color32::from_rgba_unmultiplied(11, 13, 19, base_alpha.max(244)),
        );
        painter.rect_stroke(rect, cr, Stroke::new(1.0_f32, glass(0.07)), StrokeKind::Inside);
        return;
    }

    if draw_shadow {
        soft_shadow(painter, rect, r, 24.0, 0.36);
        let aura = egui::epaint::Shadow {
            offset: [0, 4],
            blur: 32,
            spread: 0,
            color: with_alpha(art_tint, 0.12),
        };
        painter.add(aura.as_shape(rect, cr));
    }

    // Deep smoked studio body so underlying animated cover colors refract with crisp contrast
    painter.rect_filled(
        rect,
        cr,
        Color32::from_rgba_unmultiplied(10, 12, 18, base_alpha),
    );

    // [opt-07] Stack-allocated 15-triangle top ~48px sheen + upper-left refraction strip
    // (avoids filling the bottom ~90% of the screen a second time and does 0 Vec<Pos2> allocs).
    let inner = rect.shrink(0.5);
    if inner.width() >= 2.0 && inner.height() >= 2.0 {
        let mut ring = [Pos2::ZERO; 16];
        let band_h = fill_top_sheen_band(inner, (r - 0.5).max(0.0), &mut ring);
        if band_h >= 1.0 {
            let mut mesh = Mesh::default();
            mesh.vertices.reserve(17);
            mesh.indices.reserve(15 * 3);
            mesh.colored_vertex(
                pos2(inner.center().x, inner.top() + band_h),
                Color32::TRANSPARENT,
            );

            let w = inner.width().max(1.0);
            let h_band = band_h.max(1.0);
            let tint_rgb = [art_tint.r() as f32, art_tint.g() as f32, art_tint.b() as f32];
            for &pt in &ring {
                let nx = ((pt.x - inner.left()) / w).clamp(0.0, 1.0);
                let fade = (1.0 - (pt.y - inner.top()) / h_band).clamp(0.0, 1.0);
                let corner = ((1.0 - nx * 0.95) * fade).clamp(0.0, 1.0).powi(2);
                let top_sheen = fade * fade * 0.035;

                let alpha_tint = corner * 0.11;
                let rr = (tint_rgb[0] * alpha_tint + 255.0 * top_sheen).clamp(0.0, 255.0) as u8;
                let gg = (tint_rgb[1] * alpha_tint + 255.0 * top_sheen).clamp(0.0, 255.0) as u8;
                let bb = (tint_rgb[2] * alpha_tint + 255.0 * top_sheen).clamp(0.0, 255.0) as u8;
                let aa = ((alpha_tint + top_sheen) * 255.0).clamp(0.0, 255.0) as u8;
                mesh.colored_vertex(pt, Color32::from_rgba_unmultiplied(rr, gg, bb, aa));
            }
            for i in 0..15_u32 {
                mesh.add_triangle(0, 1 + i, 2 + i);
            }
            painter.add(Shape::mesh(mesh));
        }
    }

    // Subtle 1px outer studio rim + soft top specular chord
    painter.rect_stroke(rect, cr, Stroke::new(1.0_f32, glass(0.075)), StrokeKind::Inside);
    if rect.width() > r * 2.2 {
        painter.line_segment(
            [pos2(rect.left() + r, rect.top() + 1.0), pos2(rect.right() - r, rect.top() + 1.0)],
            Stroke::new(1.0_f32, glass(0.11)),
        );
    }
}

/// Paints a sleek rounded studio card (`Settings` blocks, dialogs, queue dock)
/// with clean dark tonal elevation and restrained hairline border.
pub fn paint_liquid_glass_card(
    painter: &Painter,
    rect: Rect,
    radius: u8,
    hover_t: f32,
    accent: Option<Color32>,
) {
    let cr = CornerRadius::same(radius);
    let fill = match accent {
        Some(acc) => lerp_color(
            Color32::from_rgba_unmultiplied(18, 21, 31, 175),
            with_alpha(acc, 0.18),
            0.45 + 0.30 * hover_t,
        ),
        None => Color32::from_rgba_unmultiplied(18, 21, 31, (148.0 + 34.0 * hover_t) as u8),
    };
    painter.rect_filled(rect, cr, fill);
    let rim = match accent {
        Some(acc) => with_alpha(acc, 0.32 + 0.20 * hover_t),
        None => glass(0.065 + 0.045 * hover_t),
    };
    painter.rect_stroke(rect, cr, Stroke::new(1.0_f32, rim), StrokeKind::Inside);
}

fn radial_glow(painter: &Painter, center: Pos2, rx: f32, ry: f32, color: Color32) {
    const STEPS: usize = 36;
    const RINGS: [(f32, f32); 4] = [(0.0, 1.0), (0.36, 0.56), (0.72, 0.16), (1.0, 0.0)];
    let mut mesh = Mesh::default();
    for &(t, a) in &RINGS {
        for i in 0..STEPS {
            let (s, c) = (i as f32 / STEPS as f32 * std::f32::consts::TAU).sin_cos();
            mesh.colored_vertex(center + vec2(c * rx, s * ry) * t, color.gamma_multiply(a));
        }
    }
    let at = |ring: usize, i: usize| (ring * STEPS + i % STEPS) as u32;
    for ring in 0..RINGS.len() - 1 {
        for i in 0..STEPS {
            mesh.add_triangle(at(ring, i), at(ring, i + 1), at(ring + 1, i));
            mesh.add_triangle(at(ring, i + 1), at(ring + 1, i + 1), at(ring + 1, i));
        }
    }
    painter.add(mesh);
}

pub fn ambient_backdrop(painter: &Painter, screen: Rect, accent: Color32, brightness: f32) {
    painter.rect_filled(screen, 0.0, bg_base());
    if low_spec_enabled() {
        return;
    }
    let b = brightness.clamp(0.4, 1.6);
    radial_glow(
        painter,
        pos2(
            screen.left() + screen.width() * 0.20,
            screen.top() + screen.height() * 0.16,
        ),
        screen.width() * 0.52,
        screen.height() * 0.56,
        with_alpha(accent, (0.24 * b).min(0.48)),
    );
    let secondary = lerp_color(accent, Color32::from_rgb(76, 86, 200), 0.58);
    radial_glow(
        painter,
        pos2(
            screen.left() + screen.width() * 0.84,
            screen.top() + screen.height() * 0.78,
        ),
        screen.width() * 0.44,
        screen.height() * 0.48,
        with_alpha(secondary, (0.16 * b).min(0.36)),
    );
    vgradient(painter, screen, shade(0.06), shade(0.42));
}

pub fn paint_artwork(
    ui: &Ui,
    artwork: &mut ArtworkCache,
    url: Option<&str>,
    rect: Rect,
    radius: f32,
) {
    let cr = CornerRadius::same(radius.round() as u8);
    if let Some(u) = url {
        if let Some(tex) = artwork.get_or_request(ui.ctx(), u) {
            ui.painter().add(
                egui::epaint::RectShape::filled(rect, cr, Color32::WHITE).with_texture(
                    tex.id(),
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                ),
            );
            ui.painter()
                .rect_stroke(rect, cr, Stroke::new(0.8_f32, glass(0.08)), StrokeKind::Inside);
            return;
        }
    }
    paint_music_placeholder(ui.ctx(), ui.painter(), rect, cr);
}

pub fn paint_artwork_hero(
    ui: &Ui,
    artwork: &mut ArtworkCache,
    url: Option<&str>,
    rect: Rect,
    radius: f32,
) {
    let cr = CornerRadius::same(radius.round() as u8);
    if let Some(u) = url {
        if let Some(tex) = artwork.get_or_request_hero(ui.ctx(), u) {
            ui.painter().add(
                egui::epaint::RectShape::filled(rect, cr, Color32::WHITE).with_texture(
                    tex.id(),
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                ),
            );
            ui.painter()
                .rect_stroke(rect, cr, Stroke::new(1.0_f32, glass(0.12)), StrokeKind::Inside);
            return;
        }
    }
    paint_music_placeholder(ui.ctx(), ui.painter(), rect, cr);
}

pub fn paint_equalizer_bars(painter: &Painter, rect: Rect, time: f64, color: Color32) {
    let bar_w = (rect.width() * 0.22).max(2.4);
    let gap = (rect.width() - bar_w * 3.0) / 2.0;
    let freqs = [5.2f64, 7.1, 6.0];
    let phases = [0.0f64, 2.1, 4.3];
    let cr = CornerRadius::same(2);
    for i in 0..3 {
        let wave = ((time * freqs[i] + phases[i]).sin() * 0.5 + 0.5) as f32;
        let h = rect.height() * (0.28 + 0.70 * wave);
        let x = rect.left() + i as f32 * (bar_w + gap);
        let bar = Rect::from_min_max(pos2(x, rect.bottom() - h), pos2(x + bar_w, rect.bottom()));
        painter.rect_filled(bar, cr, color);
    }
}

pub fn paint_spinner(painter: &Painter, center: Pos2, radius: f32, time: f64, color: Color32) {
    let start = (time * 5.2) as f32;
    let sweep = std::f32::consts::PI * 1.35;
    let steps = 20;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let a = start + sweep * (i as f32 / steps as f32);
        pts.push(center + vec2(a.cos() * radius, a.sin() * radius));
    }
    painter.add(Shape::line(pts, Stroke::new(2.2_f32, color)));
}

/// Moves an owned `String` directly into `layout_no_wrap` without `Painter::text`'s extra `.to_string()` clone.
#[inline]
pub(crate) fn paint_text_owned(
    painter: &Painter,
    pos: Pos2,
    align: Align2,
    text: String,
    font: FontId,
    color: Color32,
) -> Rect {
    let galley = painter.layout_no_wrap(text, font, color);
    let rect = align.anchor_size(pos, galley.size());
    painter.galley(rect.min, galley, color);
    rect
}

#[inline]
fn small_uint_string(mut n: usize) -> String {
    if n == 0 {
        return "0".to_owned();
    }
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    while n > 0 {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    std::str::from_utf8(&buf[i..]).unwrap_or("0").to_owned()
}

pub fn text_elided(
    ui: &Ui,
    pos: Pos2,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> Rect {
    let max_w = max_width.max(12.0);
    // [opt-07] Fast-path when text clearly fits `max_w`: `layout_no_wrap` skips ellipsis
    // solver and keeps egui's GalleyCache hit-rate stable even when `max_width` shifts on hover.
    if !text.contains('\n') && (text.len() as f32) * font.size * 0.72 <= max_w {
        let galley = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), color);
        if galley.size().x <= max_w {
            let rect = Rect::from_min_size(pos, galley.size());
            ui.painter().galley(pos, galley, color);
            return rect;
        }
    }
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::text::TextFormat::simple(font, color),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let rect = Rect::from_min_size(pos, galley.size());
    ui.painter().galley(pos, galley, color);
    rect
}

pub fn pill_button(ui: &mut Ui, label: &str, primary: bool, accent: Color32) -> Response {
    let font = if primary { bold(13.0) } else { semibold(13.0) };
    let fg = if primary { Color32::WHITE } else { text_primary() };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let size = galley.size() + vec2(28.0, 14.0);
    let (base_rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let h = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.14));
    let sc = spring_scale(
        ui.ctx(),
        resp.id,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );
    let rect = Rect::from_center_size(base_rect.center(), base_rect.size() * sc);
    let r = (rect.height() * 0.5).round() as u8;
    let fill = if primary {
        lerp_color(accent, Color32::WHITE, 0.10 * h)
    } else {
        lerp_color(
            Color32::from_rgba_unmultiplied(22, 26, 38, 215),
            Color32::from_rgba_unmultiplied(32, 38, 54, 230),
            h,
        )
    };
    ui.painter().rect_filled(rect, CornerRadius::same(r), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(r),
        Stroke::new(
            1.0_f32,
            if primary {
                glass(0.18 + 0.08 * h)
            } else {
                glass(0.09 + 0.06 * h)
            },
        ),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        rect.center() - galley.size() * 0.5,
        galley,
        if primary {
            Color32::WHITE
        } else {
            lerp_color(text_primary(), Color32::WHITE, h)
        },
    );
    resp
}

pub fn chip_toggle(ui: &mut Ui, label: &str, selected: bool, accent: Color32) -> Response {
    let font = semibold(12.5);
    let fg = if selected { Color32::WHITE } else { text_secondary() };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let size = galley.size() + vec2(22.0, 12.0);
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
    ui.painter().rect_filled(rect, CornerRadius::same(r), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(r),
        Stroke::new(
            1.0_f32,
            lerp_color(glass(0.075 + 0.04 * h), with_alpha(accent, 0.58), s),
        ),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        rect.center() - galley.size() * 0.5,
        galley,
        lerp_color(lerp_color(text_secondary(), text_primary(), h), Color32::WHITE, s),
    );
    resp
}

pub fn toggle_switch(ui: &mut Ui, id_salt: impl std::hash::Hash, on: &mut bool, accent: Color32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let mut changed = false;
    if resp.clicked() {
        *on = !*on;
        changed = true;
    }
    let t = ease_out_cubic(anim_bool(ui.ctx(), Id::new(("motly_sw", id_salt)), *on, 0.18));
    let bg = lerp_color(glass(0.14), accent, t);
    ui.painter().rect_filled(rect, CornerRadius::same(12), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(1.0_f32, glass(0.18)),
        StrokeKind::Inside,
    );
    let stretch = if resp.is_pointer_button_down_on() { 1.15 } else { 1.0 };
    let knob_x = egui::lerp((rect.left() + 12.0)..=(rect.right() - 12.0), t);
    ui.painter().rect_filled(
        Rect::from_center_size(pos2(knob_x, rect.center().y), vec2(18.0 * stretch, 18.0)),
        CornerRadius::same(9),
        Color32::WHITE,
    );
    changed
}

pub fn quality_pill(
    painter: &Painter,
    left_center: Pos2,
    quality: StreamQuality,
    accent: Color32,
) -> f32 {
    let label = quality.badge();
    let (fg, bg, border) = if quality.is_preview() {
        (
            AMBER_PREVIEW,
            with_alpha(AMBER_PREVIEW, 0.18),
            with_alpha(AMBER_PREVIEW, 0.42),
        )
    } else if quality.is_hq() {
        (GREEN_GO, with_alpha(GREEN_GO, 0.16), with_alpha(GREEN_GO, 0.38))
    } else {
        (text_secondary(), with_alpha(accent, 0.12), glass(0.14))
    };
    let galley = painter.layout_no_wrap(label.to_string(), bold(9.5), fg);
    let size = galley.size() + vec2(12.0, 6.0);
    let rect = Rect::from_min_size(pos2(left_center.x, left_center.y - size.y * 0.5), size);
    painter.rect_filled(rect, CornerRadius::same(6), bg);
    painter.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0_f32, border), StrokeKind::Inside);
    painter.galley(rect.center() - galley.size() * 0.5, galley, fg);
    size.x
}

#[derive(Default)]
pub struct TrackRowAction {
    pub play: bool,
    pub toggle_like: bool,
    pub enqueue: bool,
    pub remove: bool,
    pub open_artist: Option<u64>,
    // [library]
    pub row_rect: Option<Rect>,
    pub dragging: bool,
}

/// Row height used by `track_row` (keep in sync).
pub fn track_row_height(compact: bool) -> f32 {
    if compact { 48.0 } else { 58.0 }
}

/// Manual list virtualization: adds the top spacer and returns the index range of rows
/// that intersect the scroll viewport (plus a small overscan). Pair with `virtual_rows_end`.
pub fn virtual_rows_begin(
    ui: &mut Ui,
    viewport: egui::Rect,
    total: usize,
    compact: bool,
) -> std::ops::Range<usize> {
    let sy = ui.spacing().item_spacing.y;
    let stride = (track_row_height(compact) + sy).max(1.0);
    let first = ((viewport.min.y / stride).floor().max(0.0) as usize).saturating_sub(3);
    let last = (((viewport.max.y / stride).ceil().max(0.0) as usize) + 3).min(total);
    let first = first.min(last);
    if first > 0 {
        ui.add_space((first as f32 * stride - sy).max(0.0));
    }
    first..last
}

/// Bottom spacer for rows not rendered after `rows`.
pub fn virtual_rows_end(ui: &mut Ui, total: usize, rows: &std::ops::Range<usize>, compact: bool) {
    let sy = ui.spacing().item_spacing.y;
    let stride = (track_row_height(compact) + sy).max(1.0);
    let rest = total.saturating_sub(rows.end);
    if rest > 0 {
        ui.add_space((rest as f32 * stride - sy).max(0.0));
    }
}

#[allow(clippy::too_many_arguments)]
pub fn track_row(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    index: usize,
    track: &Track,
    is_current: bool,
    is_playing: bool,
    show_remove: bool,
    compact: bool,
    artwork: &mut ArtworkCache,
    accent: Color32,
    time: f64,
    lang: Language,
) -> TrackRowAction {
    let mut act = TrackRowAction::default();
    let s = tr(lang);

    let row_h = if compact { 48.0 } else { 58.0 };
    let art_side = if compact { 36.0 } else { 44.0 };
    let row_w = ui.available_width().max(260.0);
    // [library] Queue rows use click_and_drag for drag-and-drop reordering.
    let offline_rows = crate::library::with_ui_ctx(|c| c.offline_rows);
    let in_queue = show_remove && !offline_rows;
    let sense = if in_queue {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let (rect, row_resp) = ui.allocate_exact_size(vec2(row_w, row_h), sense);
    act.row_rect = Some(rect);
    if !ui.is_rect_visible(rect) {
        return act;
    }

    let id = ui.id().with(id_salt);
    let pointer_in_row = ui.rect_contains_pointer(rect);
    let h = ease_out_cubic(anim_bool(ui.ctx(), id.with("h"), pointer_in_row, 0.13));

    if is_current {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(10),
            with_alpha(accent, 0.11 + 0.04 * h),
        );
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0_f32, with_alpha(accent, 0.24)),
            StrokeKind::Inside,
        );
        let bar = Rect::from_center_size(
            pos2(rect.left() + 4.0, rect.center().y),
            vec2(3.0, if compact { 18.0 } else { 22.0 }),
        );
        ui.painter().rect_filled(bar, CornerRadius::same(2), accent);
    } else if h > 0.01 {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(10), glass(0.055 * h));
    }

    // Track number / live equalizer / play hover indicator
    let num_center = pos2(rect.left() + 20.0, rect.center().y);
    if is_current && is_playing {
        paint_equalizer_bars(
            ui.painter(),
            Rect::from_center_size(num_center, vec2(14.0, 14.0)),
            time,
            accent,
        );
    } else if pointer_in_row {
        paint_play(ui.painter(), num_center, 6.2, Color32::WHITE);
    } else {
        paint_text_owned(
            ui.painter(),
            num_center,
            Align2::CENTER_CENTER,
            small_uint_string(index + 1),
            regular(12.5),
            if is_current { accent } else { text_muted() },
        );
    }

    // Cover art thumbnail (clean 8px rounded glass border)
    let art_rect = Rect::from_center_size(
        pos2(rect.left() + 40.0 + art_side * 0.5, rect.center().y),
        Vec2::splat(art_side),
    );
    paint_artwork(ui, artwork, track.artwork_url.as_deref(), art_rect, 8.0);
    if pointer_in_row && !(is_current && is_playing) {
        ui.painter()
            .rect_filled(art_rect, CornerRadius::same(8), shade(0.42 * h));
        paint_play(
            ui.painter(),
            art_rect.center(),
            7.5,
            with_alpha(Color32::WHITE, h),
        );
    }

    // Right-aligned actions & duration
    let dur_right = rect.right() - 14.0;
    let dur_text = format_duration_ms(track.duration_ms);
    let dur_galley = ui
        .painter()
        .layout_no_wrap(dur_text, regular(12.5), text_muted());
    ui.painter().galley(
        pos2(dur_right - dur_galley.size().x, rect.center().y - dur_galley.size().y * 0.5),
        dur_galley,
        text_muted(),
    );

    let like_center = pos2(dur_right - 72.0, rect.center().y);
    let like_rect = Rect::from_center_size(like_center, vec2(30.0, 30.0));
    let like_resp = ui
        .interact(like_rect, id.with("like"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let like_resp = if like_resp.hovered() {
        like_resp.on_hover_text(if track.liked { s.unlike_tip } else { s.like_tip })
    } else {
        like_resp
    };
    let lh = ease_out_cubic(anim_bool(ui.ctx(), id.with("lh"), like_resp.hovered(), 0.12));
    if lh > 0.01 {
        ui.painter()
            .circle_filled(like_center, 14.0, glass(0.11 * lh));
    }
    if track.liked || pointer_in_row || like_resp.hovered() {
        let heart_col = if track.liked {
            accent
        } else {
            lerp_color(text_muted(), text_primary(), lh.max(h * 0.7))
        };
        let heart_sz = if like_resp.is_pointer_button_down_on() {
            12.5
        } else {
            14.0 + 1.5 * lh
        };
        paint_heart(ui.ctx(), ui.painter(), like_center, heart_sz, track.liked, heart_col);
    }
    if like_resp.clicked() {
        act.toggle_like = true;
    }

    let extra_center = pos2(like_center.x - 32.0, rect.center().y);
    let extra_rect = Rect::from_center_size(extra_center, vec2(28.0, 28.0));
    let mut consumed_click = like_resp.clicked();
    let ls = crate::library::strings::lib_tr(lang);
    if pointer_in_row || ui.rect_contains_pointer(extra_rect) {
        let extra_resp = ui
            .interact(extra_rect, id.with("extra"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let extra_resp = if extra_resp.hovered() {
            let tip = if show_remove && offline_rows {
                ls.remove_download
            } else if show_remove {
                s.remove_from_queue_tip
            } else {
                s.add_to_queue_tip
            };
            extra_resp.on_hover_text(tip)
        } else {
            extra_resp
        };
        let eh = ease_out_cubic(anim_bool(ui.ctx(), id.with("eh"), extra_resp.hovered(), 0.12));
        if eh > 0.01 {
            ui.painter()
                .circle_filled(extra_center, 13.0, glass(0.12 * eh));
        }
        let fg = lerp_color(text_secondary(), text_primary(), eh);
        paint_lucide(
            ui.ctx(),
            ui.painter(),
            if show_remove { LUCIDE_X } else { LUCIDE_PLUS },
            extra_center,
            14.5,
            fg,
        );
        if extra_resp.clicked() {
            consumed_click = true;
            if show_remove {
                act.remove = true;
            } else {
                act.enqueue = true;
            }
        }
    }

    // [library] Hover "Play next" button (non-queue rows) & Move Up/Down buttons (queue rows).
    let mut leftmost_btn_x = extra_rect.left();
    if !show_remove && pointer_in_row && rect.width() >= 420.0 {
        let pn_center = pos2(extra_center.x - 30.0, rect.center().y);
        let pn_rect = Rect::from_center_size(pn_center, vec2(28.0, 28.0));
        leftmost_btn_x = pn_rect.left();
        let pn_resp = ui
            .interact(pn_rect, id.with("play_next"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let pn_resp = if pn_resp.hovered() {
            pn_resp.on_hover_text(ls.play_next)
        } else {
            pn_resp
        };
        let pnh = ease_out_cubic(anim_bool(ui.ctx(), id.with("pnh"), pn_resp.hovered(), 0.12));
        if pnh > 0.01 {
            ui.painter()
                .circle_filled(pn_center, 13.0, glass(0.12 * pnh));
        }
        paint_lucide(
            ui.ctx(),
            ui.painter(),
            crate::ui::playlist_picker::LUCIDE_PLAY_NEXT,
            pn_center,
            14.5,
            lerp_color(text_secondary(), text_primary(), pnh),
        );
        if pn_resp.clicked() {
            consumed_click = true;
            crate::library::push_ui_action(crate::library::LibraryUiAction::PlayNext(vec![
                track.clone(),
            ]));
        }
    } else if in_queue && pointer_in_row && rect.width() >= 400.0 {
        use crate::ui::icons::{LUCIDE_CHEVRON_DOWN, LUCIDE_CHEVRON_UP};
        let dn_center = pos2(extra_center.x - 26.0, rect.center().y);
        let dn_rect = Rect::from_center_size(dn_center, vec2(24.0, 24.0));
        let up_center = pos2(dn_center.x - 24.0, rect.center().y);
        let up_rect = Rect::from_center_size(up_center, vec2(24.0, 24.0));
        leftmost_btn_x = up_rect.left();

        let dn_resp = ui
            .interact(dn_rect, id.with("q_dn"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let dn_resp = if dn_resp.hovered() {
            dn_resp.on_hover_text(ls.move_down)
        } else {
            dn_resp
        };
        if dn_resp.hovered() {
            ui.painter().circle_filled(dn_center, 11.5, glass(0.12));
        }
        paint_lucide(
            ui.ctx(),
            ui.painter(),
            LUCIDE_CHEVRON_DOWN,
            dn_center,
            14.0,
            if dn_resp.hovered() { text_primary() } else { text_secondary() },
        );
        if dn_resp.clicked() {
            consumed_click = true;
            crate::library::push_ui_action(crate::library::LibraryUiAction::QueueMove {
                from: index,
                to: index.saturating_add(1),
            });
        }

        if index > 0 {
            let up_resp = ui
                .interact(up_rect, id.with("q_up"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let up_resp = if up_resp.hovered() {
                up_resp.on_hover_text(ls.move_up)
            } else {
                up_resp
            };
            if up_resp.hovered() {
                ui.painter().circle_filled(up_center, 11.5, glass(0.12));
            }
            paint_lucide(
                ui.ctx(),
                ui.painter(),
                LUCIDE_CHEVRON_UP,
                up_center,
                14.0,
                if up_resp.hovered() { text_primary() } else { text_secondary() },
            );
            if up_resp.clicked() {
                consumed_click = true;
                crate::library::push_ui_action(crate::library::LibraryUiAction::QueueMove {
                    from: index,
                    to: index - 1,
                });
            }
        }
    }

    // Track title & artist
    let text_x = art_rect.right() + 14.0;
    let text_max_w = (leftmost_btn_x - text_x - 10.0).max(60.0);
    let title_col = if is_current { accent } else { text_primary() };
    let title_y = if compact {
        rect.center().y - 16.5
    } else {
        rect.center().y - 18.0
    };
    let artist_y = if compact {
        rect.center().y + 1.5
    } else {
        rect.center().y + 2.5
    };
    let title_rect = text_elided(
        ui,
        pos2(text_x, title_y),
        &track.title,
        semibold(if compact { 13.5 } else { 14.0 }),
        title_col,
        text_max_w - if track.is_go_plus { 42.0 } else { 0.0 },
    );

    if track.is_go_plus {
        let badge_pos = pos2(title_rect.right() + 8.0, title_rect.center().y);
        if badge_pos.x + 34.0 < leftmost_btn_x {
            let b_rect = Rect::from_center_size(badge_pos + vec2(15.0, 0.0), vec2(32.0, 16.0));
            ui.painter()
                .rect_filled(b_rect, CornerRadius::same(5), with_alpha(GREEN_GO, 0.16));
            ui.painter().text(
                b_rect.center(),
                Align2::CENTER_CENTER,
                "GO+",
                bold(8.5),
                GREEN_GO,
            );
        }
    }

    // [opt-07] Query `offline::pin_state` once per row instead of twice (`track_row` + `paint_pin_badge`).
    let (artist_x, artist_max_w) = match crate::library::offline::pin_state(track.id) {
        crate::library::offline::PinState::NotPinned => (text_x, text_max_w),
        crate::library::offline::PinState::Pinned => {
            let badge_c = pos2(text_x + 6.5, artist_y + if compact { 7.5 } else { 8.0 });
            ui.painter().circle_filled(badge_c, 6.5, with_alpha(GREEN_GO, 0.92));
            paint_lucide(
                ui.ctx(),
                ui.painter(),
                crate::ui::playlist_picker::LUCIDE_ARROW_DOWN,
                badge_c,
                9.5,
                Color32::BLACK,
            );
            if pointer_in_row {
                let pin_r = ui.interact(
                    Rect::from_center_size(badge_c, Vec2::splat(16.0)),
                    id.with(("motly_pin_badge", track.id)),
                    Sense::hover(),
                );
                if pin_r.hovered() {
                    pin_r.on_hover_text(ls.downloaded_tip);
                }
            }
            (text_x + 18.0, (text_max_w - 18.0).max(40.0))
        }
        crate::library::offline::PinState::Queued
        | crate::library::offline::PinState::Downloading(_) => {
            let badge_c = pos2(text_x + 6.5, artist_y + if compact { 7.5 } else { 8.0 });
            crate::ui::playlist_picker::paint_pin_badge(ui, badge_c, track.id, accent, time, lang);
            (text_x + 18.0, (text_max_w - 18.0).max(40.0))
        }
    };

    let artist_rect = text_elided(
        ui,
        pos2(artist_x, artist_y),
        &track.artist,
        regular(if compact { 12.0 } else { 12.5 }),
        text_secondary(),
        artist_max_w,
    );
    if let Some(aid) = track.artist_id.filter(|&id| id > 0) {
        let art_click_r = artist_rect.expand2(vec2(2.0, 2.0));
        let art_link = ui
            .interact(art_click_r, id.with("artist_link"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let art_link = if art_link.hovered() {
            art_link.on_hover_text(view_artist_profile_tip(lang, &track.artist))
        } else {
            art_link
        };
        art_link.context_menu(|ui| {
            crate::ui::playlist_picker::track_context_menu(ui, track, index, in_queue, lang);
        });
        if art_link.hovered() {
            ui.painter().line_segment(
                [
                    pos2(artist_rect.left(), artist_rect.bottom() - 1.0),
                    pos2(artist_rect.right(), artist_rect.bottom() - 1.0),
                ],
                Stroke::new(1.0_f32, with_alpha(accent, 0.78)),
            );
        }
        if art_link.clicked() {
            consumed_click = true;
            act.open_artist = Some(aid);
        }
    }

    row_resp.context_menu(|ui| {
        crate::ui::playlist_picker::track_context_menu(ui, track, index, in_queue, lang);
    });
    if in_queue && row_resp.dragged() && !consumed_click {
        act.dragging = true;
    }
    if row_resp.clicked() && !consumed_click {
        act.play = true;
    }
    if row_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    act
}

pub struct PlaylistCardAction {
    pub open: bool,
    pub play: bool,
}

pub fn playlist_card(
    ui: &mut Ui,
    playlist: &Playlist,
    card_w: f32,
    artwork: &mut ArtworkCache,
    accent: Color32,
    lang: Language,
) -> PlaylistCardAction {
    let s = tr(lang);
    let mut act = PlaylistCardAction {
        open: false,
        play: false,
    };
    let card_h = card_w + 58.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(card_w, card_h), Sense::click());
    if !ui.is_rect_visible(rect) {
        return act;
    }

    let id = ui.id().with(("pl_card", playlist.id));
    let hovered = ui.rect_contains_pointer(rect);
    let h = ease_out_cubic(anim_bool(ui.ctx(), id.with("h"), hovered, 0.16));

    paint_liquid_glass_card(ui.painter(), rect, 14, h * 0.85, None);

    let pad = 8.0;
    let art_side = card_w - pad * 2.0;
    let art_rect = Rect::from_min_size(
        rect.min + vec2(pad, pad - 1.5 * h),
        Vec2::splat(art_side),
    );
    soft_shadow(ui.painter(), art_rect, 10.0, 16.0, 0.34);
    paint_artwork(ui, artwork, playlist.artwork_url.as_deref(), art_rect, 10.0);

    // Floating high-contrast Play FAB with subtle slide-in
    let fab_center = pos2(art_rect.right() - 26.0, art_rect.bottom() - 26.0 + 5.0 * (1.0 - h));
    let fab_rect = Rect::from_center_size(fab_center, Vec2::splat(40.0));
    let mut play_clicked = false;
    if h > 0.05 {
        let fab_resp = ui
            .interact(fab_rect, id.with("fab"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(s.play_playlist_tip);
        let fh = ease_out_cubic(anim_bool(ui.ctx(), id.with("fh"), fab_resp.hovered(), 0.12));
        let r = 20.0 + fh;
        soft_shadow(
            ui.painter(),
            Rect::from_center_size(fab_center, Vec2::splat(r * 2.0)),
            r,
            14.0,
            0.44 * h,
        );
        let fab_fill = with_alpha(lerp_color(Color32::WHITE, accent, 0.12 * fh), h);
        ui.painter().circle_filled(fab_center, r, fab_fill);
        paint_play(
            ui.painter(),
            fab_center + vec2(1.2, 0.0),
            7.8,
            with_alpha(Color32::from_rgb(9, 10, 15), h),
        );
        if fab_resp.clicked() {
            play_clicked = true;
            act.play = true;
        }
    }

    let text_x = art_rect.left() + 2.0;
    text_elided(
        ui,
        pos2(text_x, art_rect.bottom() + 9.0),
        &playlist.title,
        semibold(13.5),
        text_primary(),
        art_side - 4.0,
    );
    text_elided(
        ui,
        pos2(text_x, art_rect.bottom() + 28.0),
        &playlist_subtitle(lang, playlist.track_count, &playlist.creator),
        regular(12.0),
        text_secondary(),
        art_side - 4.0,
    );

    // [library] Right-click playlist card menu (download, rename, delete, like).
    resp.context_menu(|ui| {
        crate::ui::playlist_picker::playlist_context_menu(ui, playlist, lang);
    });
    if resp.clicked() && !play_clicked {
        act.open = true;
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    act
}

#[derive(Default)]
pub struct PlaylistDetailAction {
    pub back: bool,
    pub open_creator: Option<u64>,
    pub play_all: Option<Vec<Track>>,
    pub play_shuffled: Option<Vec<Track>>,
    pub play_track_at: Option<(usize, Vec<Track>)>,
    pub toggle_like: Option<(u64, bool)>,
    pub enqueue_track: Option<Track>,
    pub open_artist: Option<u64>,
}

/// Shared Playlist / Album detail hero and scrollable tracklist view.
#[allow(clippy::too_many_arguments)]
pub fn render_playlist_detail(
    ui: &mut Ui,
    back_label: &str,
    pl: &Playlist,
    busy: bool,
    current_id: Option<u64>,
    is_playing: bool,
    compact: bool,
    artwork: &mut ArtworkCache,
    accent: Color32,
    time: f64,
    lang: Language,
) -> PlaylistDetailAction {
    use crate::ui::icons::LUCIDE_CHEVRON_LEFT;

    let s = tr(lang);
    let mut act = PlaylistDetailAction::default();

    ui.horizontal(|ui| {
        let (br, bresp) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
        let bresp = bresp.on_hover_cursor(CursorIcon::PointingHand);
        let bresp = if bresp.hovered() {
            bresp.on_hover_text(back_to_tip(lang, back_label))
        } else {
            bresp
        };
        ui.painter().circle_filled(
            br.center(),
            15.0,
            glass(if bresp.hovered() { 0.14 } else { 0.07 }),
        );
        paint_lucide(
            ui.ctx(),
            ui.painter(),
            LUCIDE_CHEVRON_LEFT,
            br.center(),
            16.0,
            text_primary(),
        );
        if bresp.clicked() {
            act.back = true;
        }
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(back_label)
                .font(semibold(13.5))
                .color(text_secondary()),
        );
    });
    ui.add_space(12.0);

    ui.horizontal(|ui| {
        let (art_r, _) = ui.allocate_exact_size(Vec2::splat(132.0), Sense::hover());
        soft_shadow(ui.painter(), art_r, 12.0, 22.0, 0.42);
        paint_artwork(ui, artwork, pl.artwork_url.as_deref(), art_r, 12.0);
        ui.add_space(18.0);
        ui.vertical(|ui| {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(if pl.is_album {
                    s.album_badge
                } else {
                    s.playlist_badge
                })
                .font(semibold(10.5))
                .color(text_muted()),
            );
            ui.label(
                egui::RichText::new(&pl.title)
                    .font(bold(24.0))
                    .color(text_primary()),
            );
            ui.horizontal(|ui| {
                if let Some(cid) = pl.creator_id.filter(|&id| id > 0) {
                    let cresp = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(&pl.creator)
                                    .font(semibold(13.0))
                                    .color(text_secondary()),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let cresp = if cresp.hovered() {
                        cresp.on_hover_text(view_artist_profile_tip(lang, &pl.creator))
                    } else {
                        cresp
                    };
                    if cresp.hovered() {
                        ui.painter().line_segment(
                            [
                                pos2(cresp.rect.left(), cresp.rect.bottom() - 1.0),
                                pos2(cresp.rect.right(), cresp.rect.bottom() - 1.0),
                            ],
                            Stroke::new(1.0_f32, with_alpha(accent, 0.78)),
                        );
                    }
                    if cresp.clicked() {
                        act.open_creator = Some(cid);
                    }
                } else {
                    ui.label(
                        egui::RichText::new(&pl.creator)
                            .font(regular(13.0))
                            .color(text_secondary()),
                    );
                }
                ui.label(
                    egui::RichText::new(format!("·  {}", tracks_count(lang, pl.track_count)))
                        .font(regular(13.0))
                        .color(text_secondary()),
                );
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if !pl.tracks.is_empty() {
                    if pill_button(ui, s.play_btn, true, accent).clicked() {
                        act.play_all = Some(pl.tracks.clone());
                    }
                    if pill_button(ui, s.shuffle_btn, false, accent).clicked() {
                        act.play_shuffled = Some(pl.tracks.clone());
                    }
                }
                // [library] Download, rename/delete own playlist, or like/unlike others'.
                crate::ui::playlist_picker::playlist_toolbar(ui, pl, accent, lang);
            });
        });
    });

    ui.add_space(16.0);
    if pl.tracks.is_empty() && busy {
        ui.vertical_centered(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
            paint_spinner(ui.painter(), r.center(), 11.0, time, accent);
        });
        return act;
    }

    // [library] Enable "Remove from this playlist" in track row menus for owned playlists.
    crate::library::set_row_playlist(Some((pl.id, crate::library::playlist_is_owned(pl))));
    egui::ScrollArea::vertical()
        .id_salt(("motly_pl_tracks", pl.id))
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let rows = virtual_rows_begin(ui, viewport, pl.tracks.len(), compact);
            for (i, t) in pl.tracks.iter().enumerate().skip(rows.start).take(rows.len()) {
                let r = track_row(
                    ui,
                    ("pl_t", pl.id, i, t.id),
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
                    act.play_track_at = Some((i, pl.tracks.clone()));
                }
                if r.toggle_like {
                    act.toggle_like = Some((t.id, !t.liked));
                }
                if r.enqueue {
                    act.enqueue_track = Some(t.clone());
                }
                if let Some(aid) = r.open_artist {
                    act.open_artist = Some(aid);
                }
            }
            virtual_rows_end(ui, pl.tracks.len(), &rows, compact);
            ui.add_space(20.0);
        });
    crate::library::set_row_playlist(None);

    act
}

pub fn empty_state(ui: &mut Ui, title: &str, subtitle: &str) {
    ui.add_space(56.0);
    ui.vertical_centered(|ui| {
        ui.label(
            egui::RichText::new(title)
                .font(semibold(17.0))
                .color(text_primary()),
        );
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(subtitle)
                .font(regular(13.5))
                .color(text_secondary()),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_uint_string_formats_track_numbers_accurately() {
        for n in [0_usize, 1, 9, 10, 42, 99, 100, 999, 1000, 65_535] {
            assert_eq!(small_uint_string(n), n.to_string());
        }
    }

    #[test]
    fn top_sheen_band_stays_within_rounded_panel_bounds() {
        let mut ring = [Pos2::ZERO; 16];
        let tall = Rect::from_min_max(pos2(10.0, 20.0), pos2(810.0, 620.0));
        let h_tall = fill_top_sheen_band(tall, 20.0, &mut ring);
        assert!((h_tall - 48.0).abs() < 1e-4);
        for pt in ring {
            assert!(pt.x >= tall.left() - 1e-4 && pt.x <= tall.right() + 1e-4);
            assert!(pt.y >= tall.top() - 1e-4 && pt.y <= tall.top() + 48.0 + 1e-4);
        }

        let short = Rect::from_min_max(pos2(0.0, 0.0), pos2(200.0, 50.0));
        let h_short = fill_top_sheen_band(short, 20.0, &mut ring);
        assert!(h_short <= 30.0 + 1e-4);
    }

    #[test]
    fn low_spec_atomic_flag_roundtrips() {
        set_low_spec_enabled(true);
        assert!(low_spec_enabled());
        set_low_spec_enabled(false);
        assert!(!low_spec_enabled());
    }
}
