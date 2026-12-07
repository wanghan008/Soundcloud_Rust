//! Pure-Rust Lucide SVG path rasterizer (4× supersampled AA textures cached per pixel size,
//! modeled on `ytm-rs`'s `vector.rs`) plus crisp parametric Heart & transport glyphs.

use std::sync::OnceLock;

use egui::{pos2, vec2, Color32, ColorImage, Id, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2};

// ── Lucide 24×24 SVG paths (ISC license) ──────────────────────────────────────
pub const LUCIDE_SEARCH: &str = "M11 3a8 8 0 1 0 0 16a8 8 0 1 0 0-16zM21 21l-4.35-4.35";
pub const LUCIDE_PLAYLISTS: &str = "M21 15V6M18.5 18a2.5 2.5 0 1 0 0-5a2.5 2.5 0 1 0 0 5zM12 12H3M16 6H3M12 18H3";
pub const LUCIDE_QUEUE: &str = "M3 12h12M3 6h18M3 18h8M19 14v8M15 18h8";
pub const LUCIDE_SETTINGS: &str = "M12 8a4 4 0 1 0 0 8a4 4 0 1 0 0-8zM12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41";
pub const LUCIDE_SLIDERS: &str = "M21 4h-7M10 4H3M21 12h-9M8 12H3M21 20h-5M12 20H3M14 2v4M8 10v4M16 18v4";
pub const LUCIDE_SHUFFLE: &str = "M2 18h1.4c1.3 0 2.5-.6 3.3-1.7l6.1-8.6c.7-1.1 2-1.7 3.3-1.7H22M18 2l4 4-4 4M2 6h1.9c1.5 0 2.9.9 3.6 2.2M22 18h-5.9c-1.3 0-2.6-.7-3.3-1.8l-.5-.8M18 14l4 4-4 4";
pub const LUCIDE_REPEAT: &str = "M17 2l4 4-4 4M3 11v-1a4 4 0 0 1 4-4h14M7 22l-4-4 4-4M21 13v1a4 4 0 0 1-4 4H3";
pub const LUCIDE_SKIP_BACK: &str = "M19 20L9 12l10-8v16zM5 19V5";
pub const LUCIDE_SKIP_FORWARD: &str = "M5 4l10 8-10 8V4zM19 5v14";
pub const LUCIDE_VOLUME_HIGH: &str = "M11 5L6 9H2v6h4l5 4V5zM15.54 8.46a5 5 0 0 1 0 7.07M19.07 4.93a10 10 0 0 1 0 14.14";
pub const LUCIDE_VOLUME_LOW: &str = "M11 5L6 9H2v6h4l5 4V5zM15.54 8.46a5 5 0 0 1 0 7.07";
pub const LUCIDE_VOLUME_MUTE: &str = "M11 5L6 9H2v6h4l5 4V5zM22 9l-6 6M16 9l6 6";
pub const LUCIDE_CHEVRON_UP: &str = "M18 15l-6-6-6 6";
pub const LUCIDE_CHEVRON_DOWN: &str = "M6 9l6 6 6-6";
pub const LUCIDE_CHEVRON_LEFT: &str = "M15 18l-6-6 6-6";
pub const LUCIDE_PLUS: &str = "M12 5v14M5 12h14";
pub const LUCIDE_X: &str = "M18 6L6 18M6 6l12 12";
pub const LUCIDE_REFRESH: &str = "M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8M21 3v5h-5";
pub const LUCIDE_MENU: &str = "M4 6h16M4 12h16M4 18h16";
pub const LUCIDE_USER: &str = "M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2M12 3a4 4 0 1 0 0 8a4 4 0 1 0 0-8z";
pub const LUCIDE_COPY: &str = "M8 8h12v12H8zM4 16H3a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v1";
pub const LUCIDE_TRASH: &str = "M3 6h18M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2";
pub const LUCIDE_SPEAKER: &str = "M4 4h16v16H4zM12 6h.01M12 10a4 4 0 1 0 0 8a4 4 0 1 0 0-8z";
pub const LUCIDE_MUSIC: &str = "M9 18V5l12-2v13M6 21a3 3 0 1 0 0-6a3 3 0 1 0 0 6zM18 19a3 3 0 1 0 0-6a3 3 0 1 0 0 6z";
pub const LUCIDE_CHECK: &str = "M20 6L9 17l-5-5";
pub const LUCIDE_EXTERNAL_LINK: &str = "M15 3h6v6M10 14L21 3M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6";
pub const LUCIDE_TIMER: &str = "M12 2a10 10 0 1 0 0 20a10 10 0 1 0 0-20zM12 6v6l4 2"; // [audio]

// ── SVG Path Flattening + 4× Supersampled Coverage Rasterizer ─────────────────

struct Tokens<'a> {
    s: &'a [u8],
    i: usize,
}

impl Tokens<'_> {
    fn skip(&mut self) {
        while self.i < self.s.len()
            && (self.s[self.i].is_ascii_whitespace() || self.s[self.i] == b',')
        {
            self.i += 1;
        }
    }

    fn command_or_number(&mut self) -> Option<Option<u8>> {
        self.skip();
        let c = *self.s.get(self.i)?;
        if c.is_ascii_alphabetic() {
            self.i += 1;
            Some(Some(c))
        } else {
            Some(None)
        }
    }

    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.s.get(self.i)?;
        self.i += 1;
        Some(c == b'1')
    }

    fn number(&mut self) -> Option<f32> {
        self.skip();
        let begin = self.i;
        let (mut dot, mut digits) = (false, false);
        while let Some(&c) = self.s.get(self.i) {
            let at_start = self.i == begin;
            match c {
                b'+' | b'-' if at_start => {}
                b'+' | b'-' if matches!(self.s[self.i - 1], b'e' | b'E') => {}
                b'0'..=b'9' => digits = true,
                b'.' if !dot => dot = true,
                b'e' | b'E' if digits => {}
                _ => break,
            }
            self.i += 1;
        }
        std::str::from_utf8(&self.s[begin..self.i]).ok()?.parse().ok()
    }
}

#[allow(clippy::too_many_arguments)]
fn flatten_arc(
    out: &mut Vec<[f32; 2]>,
    from: [f32; 2],
    to: [f32; 2],
    rx: f32,
    ry: f32,
    rot: f32,
    large: bool,
    sweep: bool,
) {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx == 0.0 || ry == 0.0 || from == to {
        out.push(to);
        return;
    }
    let (sin, cos) = rot.to_radians().sin_cos();
    let (dx, dy) = ((from[0] - to[0]) / 2.0, (from[1] - to[1]) / 2.0);
    let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    let k = x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry);
    if k > 1.0 {
        let s = k.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = (rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1).max(0.0);
    let den = (rx * rx * y1 * y1 + ry * ry * x1 * x1).max(1e-9);
    let co = (num / den).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let (cxp, cyp) = (co * rx * y1 / ry, -co * ry * x1 / rx);
    let (cx, cy) = (
        cos * cxp - sin * cyp + (from[0] + to[0]) / 2.0,
        sin * cxp + cos * cyp + (from[1] + to[1]) / 2.0,
    );
    let a0 = ((y1 - cyp) / ry).atan2((x1 - cxp) / rx);
    let a1 = ((-y1 - cyp) / ry).atan2((-x1 - cxp) / rx);
    let mut delta = a1 - a0;
    if sweep && delta < 0.0 {
        delta += std::f32::consts::TAU;
    } else if !sweep && delta > 0.0 {
        delta -= std::f32::consts::TAU;
    }
    let steps = ((delta.abs() / 0.22).ceil() as usize).clamp(4, 36);
    for i in 1..=steps {
        let a = a0 + delta * i as f32 / steps as f32;
        let (s, c) = a.sin_cos();
        out.push([
            cos * rx * c - sin * ry * s + cx,
            sin * rx * c + cos * ry * s + cy,
        ]);
    }
}

fn flatten_paths(d: &str, close_ends: bool) -> Vec<Vec<[f32; 2]>> {
    let mut tokens = Tokens {
        s: d.as_bytes(),
        i: 0,
    };
    let mut polys: Vec<Vec<[f32; 2]>> = Vec::new();
    let mut cur: Vec<[f32; 2]> = Vec::new();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let (mut sx, mut sy) = (0.0f32, 0.0f32);
    let (mut cx, mut cy) = (0.0f32, 0.0f32);
    let mut cmd = b'M';
    let mut last = b' ';

    while let Some(next) = tokens.command_or_number() {
        if let Some(c) = next {
            cmd = c;
        }
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            b'Z' => {
                if next.is_none() {
                    break;
                }
                if !cur.is_empty() {
                    if close_ends {
                        cur.push([sx, sy]);
                    }
                    polys.push(std::mem::take(&mut cur));
                }
                x = sx;
                y = sy;
            }
            b'M' => {
                let (Some(a), Some(b)) = (tokens.number(), tokens.number()) else {
                    break;
                };
                if !cur.is_empty() {
                    polys.push(std::mem::take(&mut cur));
                }
                x = a + ox;
                y = b + oy;
                sx = x;
                sy = y;
                cur.push([x, y]);
                cmd = if rel { b'l' } else { b'L' };
            }
            b'L' => {
                let (Some(a), Some(b)) = (tokens.number(), tokens.number()) else {
                    break;
                };
                x = a + ox;
                y = b + oy;
                cur.push([x, y]);
            }
            b'H' => {
                let Some(a) = tokens.number() else { break };
                x = a + ox;
                cur.push([x, y]);
            }
            b'V' => {
                let Some(a) = tokens.number() else { break };
                y = a + oy;
                cur.push([x, y]);
            }
            b'C' | b'S' => {
                let smooth = cmd.eq_ignore_ascii_case(&b'S');
                let (x1, y1) = if smooth {
                    if matches!(last.to_ascii_uppercase(), b'C' | b'S') {
                        (2.0 * x - cx, 2.0 * y - cy)
                    } else {
                        (x, y)
                    }
                } else {
                    let (Some(a), Some(b)) = (tokens.number(), tokens.number()) else {
                        break;
                    };
                    (a + ox, b + oy)
                };
                let (Some(a), Some(b), Some(e), Some(f)) = (
                    tokens.number(),
                    tokens.number(),
                    tokens.number(),
                    tokens.number(),
                ) else {
                    break;
                };
                let (x2, y2, ex, ey) = (a + ox, b + oy, e + ox, f + oy);
                for k in 1..=12 {
                    let t = k as f32 / 12.0;
                    let u = 1.0 - t;
                    cur.push([
                        u * u * u * x
                            + 3.0 * u * u * t * x1
                            + 3.0 * u * t * t * x2
                            + t * t * t * ex,
                        u * u * u * y
                            + 3.0 * u * u * t * y1
                            + 3.0 * u * t * t * y2
                            + t * t * t * ey,
                    ]);
                }
                cx = x2;
                cy = y2;
                x = ex;
                y = ey;
            }
            b'A' => {
                let (Some(rx), Some(ry), Some(rot), Some(large), Some(sweep), Some(e), Some(f)) = (
                    tokens.number(),
                    tokens.number(),
                    tokens.number(),
                    tokens.flag(),
                    tokens.flag(),
                    tokens.number(),
                    tokens.number(),
                ) else {
                    break;
                };
                let (ex, ey) = (e + ox, f + oy);
                flatten_arc(&mut cur, [x, y], [ex, ey], rx, ry, rot, large, sweep);
                x = ex;
                y = ey;
            }
            _ => break,
        }
        last = cmd;
    }
    if !cur.is_empty() {
        polys.push(cur);
    }
    polys
}

fn stroke_outline(lines: &[Vec<[f32; 2]>], width: f32) -> Vec<Vec<[f32; 2]>> {
    const ROUND: usize = 12;
    let r = width / 2.0;
    let mut out = Vec::new();
    for line in lines {
        for (i, a) in line.iter().enumerate() {
            out.push(
                (0..ROUND)
                    .map(|k| {
                        let (s, c) =
                            (-(k as f32) / ROUND as f32 * std::f32::consts::TAU).sin_cos();
                        [a[0] + c * r, a[1] + s * r]
                    })
                    .collect(),
            );
            let Some(b) = line.get(i + 1) else {
                continue;
            };
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dy);
            if len > 0.0 {
                let (nx, ny) = (-dy / len * r, dx / len * r);
                out.push(vec![
                    [a[0] + nx, a[1] + ny],
                    [b[0] + nx, b[1] + ny],
                    [b[0] - nx, b[1] - ny],
                    [a[0] - nx, a[1] - ny],
                ]);
            }
        }
    }
    out
}

fn coverage(polys: &[Vec<[f32; 2]>], w: usize, h: usize) -> Vec<f32> {
    const LINES: usize = 4;
    let mut cover = vec![0.0f32; w * h];
    let mut crossings: Vec<(f32, i32)> = Vec::new();
    for row in 0..h * LINES {
        let y = (row as f32 + 0.5) / LINES as f32;
        crossings.clear();
        for poly in polys {
            for (i, a) in poly.iter().enumerate() {
                let b = &poly[(i + 1) % poly.len()];
                if (a[1] <= y) != (b[1] <= y) {
                    crossings.push((
                        a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]),
                        if b[1] > a[1] { 1 } else { -1 },
                    ));
                }
            }
        }
        crossings.sort_by(|p, q| p.0.total_cmp(&q.0));
        let line = &mut cover[(row / LINES) * w..(row / LINES + 1) * w];
        let mut winding = 0;
        for pair in crossings.windows(2) {
            winding += pair[0].1;
            if winding == 0 {
                continue;
            }
            let (from, to) = (pair[0].0.max(0.0), pair[1].0.min(w as f32));
            if to <= from {
                continue;
            }
            for (x, c) in line
                .iter_mut()
                .enumerate()
                .take(to.ceil() as usize)
                .skip(from.floor() as usize)
            {
                let span = (x as f32 + 1.0).min(to) - (x as f32).max(from);
                *c += span.max(0.0) / LINES as f32;
            }
        }
    }
    cover
}

fn rasterize_lucide(d: &str, px: usize, stroke_units: f32) -> ColorImage {
    let scale = px as f32 / 24.0;
    let mut polys = flatten_paths(d, stroke_units > 0.0);
    for pt in polys.iter_mut().flatten() {
        *pt = [pt[0] * scale, pt[1] * scale];
    }
    if stroke_units > 0.0 {
        polys = stroke_outline(&polys, stroke_units * scale);
    }
    let cover = coverage(&polys, px, px);
    let pixels = cover
        .iter()
        .map(|c| Color32::from_white_alpha((c.clamp(0.0, 1.0) * 255.0) as u8))
        .collect();
    ColorImage {
        size: [px, px],
        source_size: Vec2::splat(px as f32),
        pixels,
    }
}

fn record_icon_key(ctx: &egui::Context, key: Id) {
    let reg = Id::new("motly_icon_registry");
    ctx.data_mut(|data| {
        let mut keys = data.get_temp::<Vec<Id>>(reg).unwrap_or_default();
        if !keys.contains(&key) {
            keys.push(key);
            data.insert_temp(reg, keys);
        }
    });
}

/// Drops cached rasterized Lucide & heart `TextureHandle`s when hiding to System Tray.
pub fn clear_icon_cache(ctx: &egui::Context) {
    let reg = Id::new("motly_icon_registry");
    let keys: Vec<Id> = ctx.data_mut(|data| {
        let out = data.get_temp::<Vec<Id>>(reg).unwrap_or_default();
        data.remove::<Vec<Id>>(reg);
        out
    });
    if !keys.is_empty() {
        ctx.data_mut(|data| {
            for k in keys {
                data.remove::<TextureHandle>(k);
            }
        });
    }
}

/// Quantizes a requested logical icon size + DPI scale into coarse canonical physical pixel
/// buckets (multiples of `8` in `16..=96`) so hover/press spring animations reuse 1 cached
/// GPU texture via bilinear UV scaling with zero mid-animation CPU SVG rasterizations.
#[inline]
pub fn quantize_icon_px(size: f32, ppp: f32) -> usize {
    // [opt-07] Group interactive icon sizes (including ±12% spring hover/press scales) into
    // stable logical tiers before physical 8px rounding so DPI scaling never splits an animation.
    let canonical_pt = if size <= 11.0 {
        11.0
    } else if size <= 22.5 {
        20.0
    } else if size <= 34.0 {
        32.0
    } else {
        48.0
    };
    (((canonical_pt * ppp.max(0.5)).ceil() as usize + 7) & !7).clamp(16, 96)
}

/// Paints a razor-sharp cached Lucide 24×24 SVG icon centered at `center`.
pub fn paint_lucide(
    ctx: &egui::Context,
    painter: &Painter,
    d: &'static str,
    center: Pos2,
    size: f32,
    color: Color32,
) {
    let ppp = ctx.pixels_per_point();
    let px = quantize_icon_px(size, ppp);
    let key = Id::new(("motly_lucide", d.as_ptr() as usize, px));
    let tex = ctx
        .data(|data| data.get_temp::<TextureHandle>(key))
        .unwrap_or_else(|| {
            let img = rasterize_lucide(d, px, 1.9);
            let t = ctx.load_texture(format!("lucide-{px}"), img, TextureOptions::LINEAR);
            ctx.data_mut(|data| data.insert_temp(key, t.clone()));
            record_icon_key(ctx, key);
            t
        });
    let rect = Rect::from_center_size(center, Vec2::splat(size.max(1.0)));
    painter.image(
        tex.id(),
        rect,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        color,
    );
}

// ── Smooth Parametric Heart (cached texture, identical quality to ytm-rs) ─────

fn heart_curve() -> &'static [[f32; 2]] {
    static CURVE: OnceLock<Vec<[f32; 2]>> = OnceLock::new();
    CURVE.get_or_init(|| {
        (0..64)
            .map(|i| {
                let t = i as f32 / 64.0 * std::f32::consts::TAU;
                let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
                [16.0 * t.sin().powi(3), -y - 2.5]
            })
            .collect()
    })
}

fn rasterize_heart(px: usize, filled: bool, stroke_px: f32) -> ColorImage {
    let s = px as f32 / 1.25 / 34.0;
    let mut pts: Vec<[f32; 2]> = heart_curve()
        .iter()
        .map(|p| [p[0] * s + px as f32 / 2.0, p[1] * s + px as f32 / 2.0])
        .collect();
    let polys = if filled {
        vec![pts]
    } else {
        pts.push(pts[0]);
        stroke_outline(&[pts], stroke_px)
    };
    let pixels = coverage(&polys, px, px)
        .iter()
        .map(|c| Color32::from_white_alpha((c.clamp(0.0, 1.0) * 255.0) as u8))
        .collect();
    ColorImage {
        size: [px, px],
        source_size: Vec2::splat(px as f32),
        pixels,
    }
}

pub fn paint_heart(
    ctx: &egui::Context,
    painter: &Painter,
    center: Pos2,
    size: f32,
    filled: bool,
    color: Color32,
) {
    let ppp = ctx.pixels_per_point();
    let side = (size * 1.25).max(1.0);
    let px = quantize_icon_px(side, ppp);
    let key = Id::new(("motly_heart", filled, px));
    let tex = ctx
        .data(|data| data.get_temp::<TextureHandle>(key))
        .unwrap_or_else(|| {
            let stroke_px = (px as f32 * 0.10).max(1.4);
            let img = rasterize_heart(px, filled, stroke_px);
            let t = ctx.load_texture(format!("heart-{filled}-{px}"), img, TextureOptions::LINEAR);
            ctx.data_mut(|data| data.insert_temp(key, t.clone()));
            record_icon_key(ctx, key);
            t
        });
    let rect = Rect::from_center_size(center, Vec2::splat(side));
    painter.image(
        tex.id(),
        rect,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        color,
    );
}

// ── Crisp Geometric Transport Glyphs ──────────────────────────────────────────

pub fn paint_play(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    let pts = vec![
        pos2(center.x - radius * 0.44, center.y - radius * 0.78),
        pos2(center.x - radius * 0.44, center.y + radius * 0.78),
        pos2(center.x + radius * 0.84, center.y),
    ];
    painter.add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
}

pub fn paint_pause(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    let w = (radius * 0.44).max(2.6);
    let h = radius * 1.44;
    let gap = radius * 0.44;
    let cr = egui::CornerRadius::same((w * 0.45).round() as u8);
    painter.rect_filled(
        Rect::from_center_size(pos2(center.x - gap, center.y), vec2(w, h)),
        cr,
        color,
    );
    painter.rect_filled(
        Rect::from_center_size(pos2(center.x + gap, center.y), vec2(w, h)),
        cr,
        color,
    );
}

pub fn paint_brand_mark(painter: &Painter, center: Pos2, radius: f32, accent: Color32) {
    let heights = [0.42f32, 0.72, 1.0, 0.72, 0.42];
    let bar_w = (radius * 0.26).max(2.4);
    let step = radius * 0.38;
    let start_x = center.x - step * 2.0;
    let cr = egui::CornerRadius::same((bar_w * 0.5).ceil() as u8);
    for (i, h) in heights.iter().enumerate() {
        let bh = radius * 1.55 * h;
        let rect = Rect::from_center_size(pos2(start_x + i as f32 * step, center.y), vec2(bar_w, bh));
        painter.rect_filled(rect, cr, accent);
    }
}

pub fn paint_repeat_one(
    ctx: &egui::Context,
    painter: &Painter,
    center: Pos2,
    size: f32,
    color: Color32,
) {
    paint_lucide(ctx, painter, LUCIDE_REPEAT, center, size, color);
    painter.text(
        center + vec2(0.0, 0.5),
        egui::Align2::CENTER_CENTER,
        "1",
        crate::ui::theme::bold((size * 0.44).max(7.5)),
        color,
    );
}

pub fn paint_music_placeholder(
    ctx: &egui::Context,
    painter: &Painter,
    rect: Rect,
    cr: egui::CornerRadius,
) {
    painter.rect_filled(rect, cr, crate::ui::theme::glass_modal());
    painter.rect_stroke(
        rect,
        cr,
        egui::Stroke::new(0.8_f32, crate::ui::theme::glass(0.09)),
        egui::StrokeKind::Inside,
    );
    let icon_sz = (rect.width().min(rect.height()) * 0.42).clamp(14.0, 48.0);
    paint_lucide(
        ctx,
        painter,
        LUCIDE_MUSIC,
        rect.center(),
        icon_sz,
        crate::ui::theme::TEXT_MUTED,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantize_icon_px_stays_aligned_and_bounded() {
        for ppp in [0.75_f32, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
            for sz in [1.0_f32, 9.5, 13.0, 16.0, 19.0, 28.0, 48.0, 140.0] {
                let px = quantize_icon_px(sz, ppp);
                assert!((16..=96).contains(&px), "px={px} out of 16..=96 for sz={sz}, ppp={ppp}");
                assert_eq!(px % 8, 0, "px={px} must be a multiple of 8");
            }
        }
    }

    #[test]
    fn hover_and_press_spring_scales_never_cross_raster_buckets() {
        // Every interactive Lucide icon size used across player_bar.rs & widgets.rs
        let base_sizes = [13.0_f32, 13.5, 14.0, 14.5, 15.0, 15.5, 16.0, 16.5, 17.5, 18.0, 19.0];
        let dpis = [1.0_f32, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

        for ppp in dpis {
            for base in base_sizes {
                let rest_px = quantize_icon_px(base, ppp);
                // spring_scale spans [0.89, 1.06] from full press to full hover lift
                for step in 0..=34 {
                    let sc = 0.89 + (step as f32 / 34.0) * (1.06 - 0.89);
                    let anim_px = quantize_icon_px(base * sc, ppp);
                    assert_eq!(
                        anim_px, rest_px,
                        "bucket thrash for icon base={base} at sc={sc:.3}, ppp={ppp}"
                    );
                }
            }

            // Heart animations: track_row (12.5 press .. 15.5 hover) & player_bar (15.5 * sc)
            let heart_rest = quantize_icon_px(14.0 * 1.25, ppp);
            for step in 0..=40 {
                let heart_sz = 12.5 + (step as f32 / 40.0) * (15.5 * 1.06 - 12.5);
                assert_eq!(
                    quantize_icon_px(heart_sz * 1.25, ppp),
                    heart_rest,
                    "heart bucket thrash at heart_sz={heart_sz:.3}, ppp={ppp}"
                );
            }
        }
    }

    #[test]
    fn rasterize_lucide_and_heart_produce_valid_coverage_at_canonical_buckets() {
        let lucide = rasterize_lucide(LUCIDE_PLAYLISTS, 24, 1.9);
        assert_eq!(lucide.size, [24, 24]);
        assert!(lucide.pixels.iter().any(|c| c.a() > 0));

        let heart_outline = rasterize_heart(24, false, 2.4);
        assert_eq!(heart_outline.size, [24, 24]);
        assert!(heart_outline.pixels.iter().any(|c| c.a() > 0));
    }
}
