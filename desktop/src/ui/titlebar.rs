//! `ytm-rs`-style frameless integrated titlebar: draggable top bar, double-click
//! maximize/restore, 8-way edge resizing, and sleek top-right window controls.

use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, Id, Pos2, Rect, ResizeDirection, Sense, Stroke,
    StrokeKind, Ui, ViewportCommand,
};

use crate::i18n::{tr, Language};
use crate::ui::theme::{
    anim_bool, ease_out_cubic, glass, lerp_color, text_primary, text_secondary,
};

pub const TITLEBAR_HEIGHT: f32 = 54.0;
const BTN_W: f32 = 36.0;
const BTN_H: f32 = 28.0;
const BTN_GAP: f32 = 3.0;
const EDGE: f32 = 5.0;
const CORNER: f32 = 14.0;

/// Width reserved at the top-right corner for the 3 custom window control buttons.
pub fn right_controls_width(frameless: bool) -> f32 {
    if frameless {
        3.0 * BTN_W + 2.0 * BTN_GAP + 14.0
    } else {
        0.0
    }
}

/// Interactive drag & double-click-maximize strip for the top of the window.
/// Must be registered BEFORE clickable widgets sitting on top of the strip.
pub fn drag_area(ui: &Ui, rect: Rect, id_salt: &str, frameless: bool) {
    if !frameless {
        return;
    }
    let resp = ui.interact(rect, Id::new(("motly_tb_drag", id_salt)), Sense::click());
    let pressed_key = resp.id.with("pressed");
    let (pressed, down, dragging) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.is_decidedly_dragging(),
        )
    });
    if pressed {
        let here = resp.is_pointer_button_down_on();
        ui.ctx().data_mut(|d| d.insert_temp(pressed_key, here));
    } else if !down {
        ui.ctx().data_mut(|d| d.remove::<bool>(pressed_key));
    }
    if resp.double_clicked() {
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
    } else if down
        && dragging
        && ui
            .ctx()
            .data_mut(|d| d.remove_temp::<bool>(pressed_key))
            .unwrap_or(false)
    {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

/// Renders sleek custom minimize / maximize-restore / close buttons seamlessly
/// in the top-right corner over the foreground layer.
pub fn render_window_controls(ctx: &egui::Context, frameless: bool, lang: Language) {
    if !frameless {
        return;
    }
    let s = tr(lang);
    let screen = ctx.content_rect();
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let total_w = 3.0 * BTN_W + 2.0 * BTN_GAP + 12.0;
    let notch_h = BTN_H + 8.0;
    let inset = 10.0;
    let notch_rect = Rect::from_min_max(
        pos2(screen.right() - total_w - inset, screen.top() + inset),
        pos2(screen.right() - inset, screen.top() + inset + notch_h),
    );

    egui::Area::new(Id::new("motly_window_controls"))
        .order(egui::Order::Foreground)
        .fixed_pos(notch_rect.min)
        .show(ctx, |ui| {
            ui.set_clip_rect(screen);
            let p = ui.painter();

            let start_x = notch_rect.right() - 6.0 - (3.0 * BTN_W + 2.0 * BTN_GAP);
            let top_y = notch_rect.top() + 4.0;
            let specs = [
                (BtnKind::Minimize, s.win_minimize),
                if maximized {
                    (BtnKind::Restore, s.win_restore)
                } else {
                    (BtnKind::Maximize, s.win_maximize)
                },
                (BtnKind::Close, s.win_close),
            ];

            for (idx, (kind, tip)) in specs.into_iter().enumerate() {
                let r = Rect::from_min_size(
                    pos2(start_x + idx as f32 * (BTN_W + BTN_GAP), top_y),
                    vec2(BTN_W, BTN_H),
                );
                let resp = ui
                    .interact(r, Id::new(("motly_win_btn", idx)), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(tip);
                let h = ease_out_cubic(anim_bool(ctx, resp.id.with("h"), resp.hovered(), 0.12));
                let down = resp.is_pointer_button_down_on();

                let fg = if kind == BtnKind::Close {
                    let red = if down {
                        Color32::from_rgb(0xB8, 0x0F, 0x1D)
                    } else {
                        Color32::from_rgb(0xE8, 0x11, 0x23)
                    };
                    if h > 0.01 {
                        p.rect_filled(r, CornerRadius::same(8), red.gamma_multiply(h));
                    }
                    lerp_color(text_secondary(), Color32::WHITE, h)
                } else {
                    if h > 0.01 {
                        p.rect_filled(
                            r,
                            CornerRadius::same(8),
                            glass(if down { 0.15 } else { 0.09 } * h),
                        );
                    }
                    lerp_color(text_secondary(), text_primary(), h)
                };

                let px = 1.0 / ctx.pixels_per_point();
                let snap = |pt: Pos2| {
                    pos2(
                        (pt.x / px).round() * px + px * 0.5,
                        (pt.y / px).round() * px + px * 0.5,
                    )
                };
                let c = snap(r.center());
                let stroke = Stroke::new(1.1_f32, fg);
                match kind {
                    BtnKind::Minimize => {
                        p.line_segment([c + vec2(-5.0, 0.5), c + vec2(5.0, 0.5)], stroke);
                    }
                    BtnKind::Maximize => {
                        p.rect_stroke(
                            Rect::from_center_size(c, vec2(9.5, 9.5)),
                            CornerRadius::same(2),
                            stroke,
                            StrokeKind::Middle,
                        );
                    }
                    BtnKind::Restore => {
                        p.rect_stroke(
                            Rect::from_center_size(c + vec2(-1.2, 1.2), vec2(7.5, 7.5)),
                            CornerRadius::same(1),
                            stroke,
                            StrokeKind::Middle,
                        );
                        let back = Rect::from_center_size(c + vec2(1.2, -1.2), vec2(7.5, 7.5));
                        p.line_segment([pos2(back.left() + 2.0, back.top()), back.right_top()], stroke);
                        p.line_segment(
                            [back.right_top(), pos2(back.right(), back.bottom() - 2.0)],
                            stroke,
                        );
                    }
                    BtnKind::Close => {
                        p.line_segment([c + vec2(-4.5, -4.5), c + vec2(4.5, 4.5)], stroke);
                        p.line_segment([c + vec2(-4.5, 4.5), c + vec2(4.5, -4.5)], stroke);
                    }
                }

                if resp.clicked() {
                    match kind {
                        BtnKind::Minimize => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                        BtnKind::Maximize => ctx.send_viewport_cmd(ViewportCommand::Maximized(true)),
                        BtnKind::Restore => ctx.send_viewport_cmd(ViewportCommand::Maximized(false)),
                        BtnKind::Close => ctx.send_viewport_cmd(ViewportCommand::Close),
                    }
                }
            }
        });
}

/// Invisible 8-way resize hit borders around a frameless window (disabled when maximized).
pub fn handle_resize_edges(ctx: &egui::Context, frameless: bool) {
    if !frameless {
        return;
    }
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    if maximized {
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let s = ctx.content_rect();
    let left = pos.x < s.left() + EDGE;
    let right = pos.x > s.right() - EDGE;
    let top = pos.y < s.top() + EDGE;
    let bottom = pos.y > s.bottom() - EDGE;
    let near_left = pos.x < s.left() + CORNER;
    let near_right = pos.x > s.right() - CORNER;
    let near_top = pos.y < s.top() + CORNER;
    let near_bottom = pos.y > s.bottom() - CORNER;

    let dir = match (left, right, top, bottom) {
        (true, _, true, _) | (true, _, _, _) if near_top && left => Some(ResizeDirection::NorthWest),
        (_, true, true, _) | (_, true, _, _) if near_top && right => Some(ResizeDirection::NorthEast),
        (true, _, _, true) | (true, _, _, _) if near_bottom && left => Some(ResizeDirection::SouthWest),
        (_, true, _, true) | (_, true, _, _) if near_bottom && right => Some(ResizeDirection::SouthEast),
        (_, _, true, _) if near_left => Some(ResizeDirection::NorthWest),
        (_, _, true, _) if near_right => Some(ResizeDirection::NorthEast),
        (_, _, _, true) if near_left => Some(ResizeDirection::SouthWest),
        (_, _, _, true) if near_right => Some(ResizeDirection::SouthEast),
        (true, _, _, _) => Some(ResizeDirection::West),
        (_, true, _, _) => Some(ResizeDirection::East),
        (_, _, true, _) => Some(ResizeDirection::North),
        (_, _, _, true) => Some(ResizeDirection::South),
        _ => None,
    };

    if let Some(dir) = dir {
        let cursor = match dir {
            ResizeDirection::North | ResizeDirection::South => CursorIcon::ResizeVertical,
            ResizeDirection::East | ResizeDirection::West => CursorIcon::ResizeHorizontal,
            ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::ResizeNwSe,
            ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::ResizeNeSw,
        };
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BtnKind {
    Minimize,
    Maximize,
    Restore,
    Close,
}
