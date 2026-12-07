//! Floating rounded studio sidebar (`CornerRadius::same(18)`) with animated
//! icon-rail collapse, smooth sliding tonal active capsule, Lucide icons, and playlists.

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Margin, Rect, ScrollArea, Sense, Ui,
    Vec2,
};

use crate::artwork::ArtworkCache;
use crate::i18n::{tracks_count, tr, Language};
use crate::models::{NavTab, Playlist};
use crate::ui::icons::{
    paint_brand_mark, paint_heart, paint_lucide, LUCIDE_MENU, LUCIDE_PLAYLISTS, LUCIDE_QUEUE,
    LUCIDE_SEARCH, LUCIDE_SETTINGS,
};
use crate::ui::theme::{
    anim_bool, bold, ease_in_out, ease_out_cubic, glass, lerp_color, regular, semibold, with_alpha,
    text_muted, text_primary, text_secondary,
};
use crate::ui::widgets::{paint_artwork, paint_liquid_glass_panel, text_elided};

pub const SIDEBAR_FULL_W: f32 = 248.0;
pub const SIDEBAR_RAIL_W: f32 = 82.0;
pub const SIDEBAR_AUTO_RAIL_MAX_W: f32 = 860.0;
pub const SIDEBAR_BOTTOM_RESERVE_H: f32 = 46.0;
pub const SIDEBAR_PLAYLISTS_MIN_H: f32 = 56.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SidebarVerticalLayout {
    pub header_rect: Rect,
    pub middle_rect: Rect,
    pub footer_divider_y: f32,
    pub settings_rect: Rect,
}

/// Effective visual icon-rail state: auto-collapses when viewport width `< 860px`
/// without mutating the user's persisted `*props.collapsed` preference.
#[inline]
pub fn effective_sidebar_collapsed(user_collapsed: bool, screen_width: f32) -> bool {
    user_collapsed || screen_width < SIDEBAR_AUTO_RAIL_MAX_W
}

/// Reserves the bottom `46px` (`Settings` row + thin top divider) FIRST inside `inner` so
/// `Settings` is always pinned inside `glass_rect` and 100% clickable down to `H = 400px`.
pub fn compute_sidebar_vertical_layout(inner: Rect) -> SidebarVerticalLayout {
    let head_h = 34.0_f32.min(inner.height().max(0.0));
    let header_rect = Rect::from_min_size(inner.min, vec2(inner.width(), head_h));

    let footer_h = SIDEBAR_BOTTOM_RESERVE_H.min((inner.height() - head_h).max(0.0));
    let footer_top = inner.bottom() - footer_h;
    let footer_divider_y = footer_top + 1.0;
    let settings_h = 40.0_f32.min(footer_h);
    let settings_rect = Rect::from_min_size(
        pos2(inner.left(), inner.bottom() - settings_h),
        vec2(inner.width(), settings_h),
    );

    let header_gap = if inner.height() < 360.0 { 8.0 } else { 14.0 };
    let mid_top = (header_rect.bottom() + header_gap).min(footer_top);
    let mid_bottom = (footer_top - 4.0).max(mid_top);
    let middle_rect = Rect::from_min_max(
        pos2(inner.left(), mid_top),
        pos2(inner.right(), mid_bottom),
    );

    SidebarVerticalLayout {
        header_rect,
        middle_rect,
        footer_divider_y,
        settings_rect,
    }
}

/// Computes whether the 6 primary navigation rows need vertical scrolling inside `middle_h`
/// and whether enough vertical room (`>= 56px`) remains below primary nav for `"PLAYLISTS +"`.
#[inline]
pub fn sidebar_middle_metrics(middle_h: f32, item_spacing_y: f32) -> (bool, bool, f32) {
    let nav_rows_h = 6.0 * 40.0 + 5.0 * item_spacing_y;
    let needs_nav_scroll = middle_h + 0.5 < nav_rows_h;
    let rem_below_nav = (middle_h - nav_rows_h).max(0.0);
    let show_playlists = rem_below_nav >= SIDEBAR_PLAYLISTS_MIN_H;
    (needs_nav_scroll, show_playlists, rem_below_nav)
}

pub struct SidebarProps<'a> {
    pub active_tab: &'a mut NavTab,
    pub now_playing_open: bool,
    pub collapsed: &'a mut bool,
    pub artwork: &'a mut ArtworkCache,
    pub playlists: &'a [Playlist],
    pub selected_playlist_id: Option<u64>,
    pub likes_count: usize,
    pub queue_count: usize,
    pub accent: Color32,
    pub dominant_tint: Color32,
    pub opacity_mul: f32,
    pub frameless: bool,
    pub lang: Language,
}

#[derive(Default)]
pub struct SidebarAction {
    pub tab_clicked: Option<NavTab>,
    pub open_playlist: Option<u64>,
    pub collapsed_changed: bool,
}

pub fn render_sidebar(ctx: &egui::Context, props: SidebarProps<'_>) -> SidebarAction {
    let mut action = SidebarAction::default();
    let s = tr(props.lang);
    let screen_w = ctx.content_rect().width();
    let auto_rail = screen_w < SIDEBAR_AUTO_RAIL_MAX_W;
    let is_rail = effective_sidebar_collapsed(*props.collapsed, screen_w);
    let t = ease_in_out(anim_bool(
        ctx,
        Id::new("motly_sidebar_collapse"),
        is_rail,
        0.24,
    ));
    let width = egui::lerp(SIDEBAR_FULL_W..=SIDEBAR_RAIL_W, t);
    let panel_alpha = props.opacity_mul.clamp(0.0, 1.0);
    let label_alpha = (((1.0 - t) * 1.6 - 0.6).clamp(0.0, 1.0)) * panel_alpha;

    // Outer transparent margin creates a true floating island over the moving cover backdrop.
    let frame = egui::Frame::NONE
        .fill(Color32::TRANSPARENT)
        .inner_margin(Margin {
            left: 10,
            right: 5,
            top: 10,
            bottom: 6,
        });

    egui::SidePanel::left("motly_sidebar")
        .exact_width(width)
        .resizable(false)
        .frame(frame)
        .show_separator_line(false)
        .show(ctx, |ui| {
            let glass_rect = ui.max_rect();
            let clip_glass = glass_rect.shrink(1.5);
            let base_a = (188.0 * panel_alpha).round() as u8;
            paint_liquid_glass_panel(
                ui.painter(),
                glass_rect,
                18,
                base_a,
                props.dominant_tint,
                panel_alpha > 0.25,
            );

            let inner = glass_rect.shrink2(vec2(10.0, 12.0));
            let vlayout = compute_sidebar_vertical_layout(inner);

            let mut head_ui = ui.new_child(egui::UiBuilder::new().max_rect(vlayout.header_rect));
            head_ui.set_clip_rect(clip_glass);

            // Top drag zone inside sidebar for frameless window dragging
            crate::ui::titlebar::drag_area(
                &head_ui,
                Rect::from_min_size(
                    glass_rect.min,
                    vec2(glass_rect.width(), crate::ui::titlebar::TITLEBAR_HEIGHT),
                ),
                "sidebar",
                props.frameless,
            );

            // ── 1. Header: Collapse Button + MotlySCL Brand ──────────────────
            let head_rect = vlayout.header_rect;
            let menu_center = pos2(head_rect.left() + 24.0, head_rect.center().y);
            let menu_rect = Rect::from_center_size(menu_center, vec2(36.0, 32.0));
            let menu_sense = if auto_rail {
                Sense::hover()
            } else {
                Sense::click()
            };
            let mut menu_resp =
                head_ui.interact(menu_rect, head_ui.id().with("menu_toggle"), menu_sense);
            if !auto_rail {
                menu_resp = menu_resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if is_rail {
                        s.sidebar_expand
                    } else {
                        s.sidebar_collapse
                    });
            }
            let mh = ease_out_cubic(anim_bool(
                ctx,
                menu_resp.id.with("h"),
                !auto_rail && menu_resp.hovered(),
                0.14,
            ));
            if mh > 0.01 {
                head_ui
                    .painter()
                    .circle_filled(menu_center, 16.0, glass(0.10 * mh * panel_alpha));
            }
            paint_lucide(
                ctx,
                head_ui.painter(),
                LUCIDE_MENU,
                menu_center,
                18.0,
                with_alpha(lerp_color(text_secondary(), text_primary(), mh), panel_alpha),
            );
            if !auto_rail && menu_resp.clicked() {
                *props.collapsed = !*props.collapsed;
                action.collapsed_changed = true;
            }

            if label_alpha > 0.02 {
                let logo_c = pos2(head_rect.left() + 58.0, head_rect.center().y);
                paint_brand_mark(
                    head_ui.painter(),
                    logo_c,
                    11.0,
                    with_alpha(props.accent, label_alpha),
                );
                head_ui.painter().text(
                    pos2(logo_c.x + 19.0, head_rect.center().y),
                    Align2::LEFT_CENTER,
                    "MotlySCL",
                    bold(16.5),
                    with_alpha(text_primary(), label_alpha),
                );
            }

            // ── 2. Middle Region: Primary Nav + Conditional Playlists ────────
            let mut middle_ui = ui.new_child(egui::UiBuilder::new().max_rect(vlayout.middle_rect));
            middle_ui.set_clip_rect(vlayout.middle_rect.intersect(clip_glass));

            let ls = crate::library::strings::lib_tr(props.lang);
            let (signed_in, history_count) =
                crate::library::with_ui_ctx(|c| (c.user_id.is_some(), c.history_count));
            let (needs_nav_scroll, show_playlists, _) = sidebar_middle_metrics(
                vlayout.middle_rect.height(),
                middle_ui.spacing().item_spacing.y,
            );

            {
                let mut draw_primary_nav = |nav_ui: &mut Ui| {
                    // [discover] Home destination on top (self-drawn pill, so the sliding indicator
                    // indices of the rows below stay unchanged).
                    let home_selected =
                        !props.now_playing_open && *props.active_tab == NavTab::Home;
                    if render_nav_row(
                        nav_ui,
                        NavTab::Home,
                        crate::i18n::dtr(props.lang).nav_home,
                        None,
                        home_selected,
                        true,
                        is_rail,
                        label_alpha,
                        panel_alpha,
                        props.accent,
                    ) {
                        *props.active_tab = NavTab::Home;
                        action.tab_clicked = Some(NavTab::Home);
                    }

                    let nav_items = [
                        (NavTab::Search, s.nav_search, None),
                        (
                            NavTab::Likes,
                            s.nav_likes,
                            (props.likes_count > 0).then_some(props.likes_count),
                        ),
                        (
                            NavTab::Playlists,
                            s.nav_playlists,
                            (!props.playlists.is_empty()).then_some(props.playlists.len()),
                        ),
                        (
                            NavTab::Queue,
                            s.nav_queue,
                            (props.queue_count > 0).then_some(props.queue_count),
                        ),
                        // [library]
                        (
                            NavTab::History,
                            ls.nav_history,
                            (history_count > 0).then_some(history_count),
                        ),
                    ];

                    // Pre-paint the sliding active glass pill before text so text stays crisp on top.
                    // Animate the relative offset so scroll/resize never lags the indicator.
                    let nav_start_y = nav_ui.cursor().top();
                    let row_h = 40.0;
                    let row_stride = row_h + nav_ui.spacing().item_spacing.y;
                    let active_top_idx = match *props.active_tab {
                        NavTab::Search => Some(0usize),
                        NavTab::Likes => Some(1),
                        NavTab::Playlists if props.selected_playlist_id.is_none() => Some(2),
                        NavTab::Queue => Some(3),
                        // [library]
                        NavTab::History => Some(4),
                        _ => None,
                    };
                    if !props.now_playing_open {
                        if let Some(idx) = active_top_idx {
                            let target_rel_y = idx as f32 * row_stride;
                            let pill_rel_y = ctx.animate_value_with_time(
                                Id::new("motly_sidebar_nav_slide_y"),
                                target_rel_y,
                                0.22,
                            );
                            let pill_y = nav_start_y + pill_rel_y;
                            let pill_rect = Rect::from_min_size(
                                pos2(nav_ui.min_rect().left(), pill_y),
                                vec2(nav_ui.available_width(), row_h),
                            );
                            nav_ui.painter().rect_filled(
                                pill_rect,
                                CornerRadius::same(10),
                                with_alpha(props.accent, 0.15 * panel_alpha),
                            );
                            let bar = Rect::from_center_size(
                                pos2(pill_rect.left() + 3.0, pill_rect.center().y),
                                vec2(3.0, 18.0),
                            );
                            nav_ui.painter().rect_filled(
                                bar,
                                CornerRadius::same(2),
                                with_alpha(props.accent, panel_alpha),
                            );
                        }
                    }

                    for (tab, label, badge) in nav_items {
                        let selected = !props.now_playing_open
                            && *props.active_tab == tab
                            && !(tab == NavTab::Playlists && props.selected_playlist_id.is_some());
                        if render_nav_row(
                            nav_ui,
                            tab,
                            label,
                            badge,
                            selected,
                            false,
                            is_rail,
                            label_alpha,
                            panel_alpha,
                            props.accent,
                        ) {
                            *props.active_tab = tab;
                            action.tab_clicked = Some(tab);
                        }
                    }
                };

                if needs_nav_scroll {
                    ScrollArea::vertical()
                        .id_salt("motly_sidebar_nav_scroll")
                        .auto_shrink([false, false])
                        .max_height(vlayout.middle_rect.height())
                        .scroll_bar_visibility(if is_rail {
                            egui::scroll_area::ScrollBarVisibility::AlwaysHidden
                        } else {
                            egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded
                        })
                        .show(&mut middle_ui, |nav_ui| {
                            draw_primary_nav(nav_ui);
                        });
                } else {
                    draw_primary_nav(&mut middle_ui);
                }
            }

            if !needs_nav_scroll && show_playlists {
                middle_ui.add_space(10.0);
                let (div, _) = middle_ui
                    .allocate_exact_size(vec2(middle_ui.available_width(), 1.0), Sense::hover());
                middle_ui.painter().rect_filled(
                    div.shrink2(vec2(6.0, 0.0)),
                    0.0,
                    glass(0.08 * panel_alpha),
                );
                middle_ui.add_space(8.0);

                let list_h = middle_ui.available_height().max(0.0);
                middle_ui.allocate_ui(vec2(middle_ui.available_width(), list_h), |ui| {
                    if label_alpha > 0.02 && (!props.playlists.is_empty() || signed_in) {
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new(s.sidebar_playlists_header)
                                    .font(semibold(10.5))
                                    .color(with_alpha(text_muted(), label_alpha)),
                            );
                        });
                        ui.add_space(4.0);
                    }

                    ScrollArea::vertical()
                        .id_salt("motly_sidebar_playlists")
                        .auto_shrink([false, false])
                        .min_scrolled_height(0.0)
                        .scroll_bar_visibility(if is_rail {
                            egui::scroll_area::ScrollBarVisibility::AlwaysHidden
                        } else {
                            egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded
                        })
                        .show(ui, |ui| {
                            for pl in props.playlists {
                                let selected = !props.now_playing_open
                                    && *props.active_tab == NavTab::Playlists
                                    && props.selected_playlist_id == Some(pl.id);
                                let (rect, mut resp) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 44.0),
                                    Sense::click(),
                                );
                                if !ui.is_rect_visible(rect) {
                                    continue;
                                }
                                resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                                if is_rail {
                                    resp = resp.on_hover_text(&pl.title);
                                }
                                let h = ease_out_cubic(anim_bool(
                                    ctx,
                                    resp.id.with("h"),
                                    resp.hovered(),
                                    0.14,
                                ));
                                if selected {
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(10),
                                        with_alpha(props.accent, (0.14 + 0.03 * h) * panel_alpha),
                                    );
                                    let bar = Rect::from_center_size(
                                        pos2(rect.left() + 3.0, rect.center().y),
                                        vec2(3.0, 18.0),
                                    );
                                    ui.painter().rect_filled(
                                        bar,
                                        CornerRadius::same(2),
                                        with_alpha(props.accent, panel_alpha),
                                    );
                                } else if h > 0.01 {
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(10),
                                        glass(0.055 * h * panel_alpha),
                                    );
                                }

                                let thumb = Rect::from_center_size(
                                    pos2(rect.left() + 24.0, rect.center().y),
                                    Vec2::splat(32.0),
                                );
                                paint_artwork(
                                    ui,
                                    props.artwork,
                                    pl.artwork_url.as_deref(),
                                    thumb,
                                    8.0,
                                );

                                if label_alpha > 0.02 {
                                    let tx = thumb.right() + 10.0;
                                    let tw = (rect.right() - tx - 6.0).max(20.0);
                                    text_elided(
                                        ui,
                                        pos2(tx, rect.center().y - 15.0),
                                        &pl.title,
                                        semibold(12.5),
                                        with_alpha(
                                            if selected { props.accent } else { text_primary() },
                                            label_alpha,
                                        ),
                                        tw,
                                    );
                                    text_elided(
                                        ui,
                                        pos2(tx, rect.center().y + 2.0),
                                        &tracks_count(props.lang, pl.track_count),
                                        regular(11.0),
                                        with_alpha(text_muted(), label_alpha),
                                        tw,
                                    );
                                }

                                // [library]
                                resp.context_menu(|ui| {
                                    crate::ui::playlist_picker::playlist_context_menu(
                                        ui, pl, props.lang,
                                    );
                                });
                                if resp.clicked() {
                                    action.open_playlist = Some(pl.id);
                                }
                            }
                        });
                });
            }

            // ── 3. Bottom Pinned Settings Row (Reserved FIRST, Always Visible) ──
            let footer_div = Rect::from_min_max(
                pos2(inner.left() + 6.0, vlayout.footer_divider_y),
                pos2(inner.right() - 6.0, vlayout.footer_divider_y + 1.0),
            );
            ui.painter()
                .rect_filled(footer_div, 0.0, glass(0.08 * panel_alpha));

            let mut footer_ui = ui.new_child(egui::UiBuilder::new().max_rect(vlayout.settings_rect));
            footer_ui.set_clip_rect(clip_glass);
            let settings_selected = !props.now_playing_open && *props.active_tab == NavTab::Settings;
            if render_nav_row(
                &mut footer_ui,
                NavTab::Settings,
                s.nav_settings,
                None,
                settings_selected,
                true,
                is_rail,
                label_alpha,
                panel_alpha,
                props.accent,
            ) {
                *props.active_tab = NavTab::Settings;
                action.tab_clicked = Some(NavTab::Settings);
            }
        });

    action
}

#[allow(clippy::too_many_arguments)]
fn render_nav_row(
    ui: &mut Ui,
    tab: NavTab,
    label: &str,
    badge: Option<usize>,
    selected: bool,
    draw_self_pill: bool,
    is_rail: bool,
    label_alpha: f32,
    panel_alpha: f32,
    accent: Color32,
) -> bool {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if is_rail {
        resp = resp.on_hover_text(label);
    }

    let h = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.14));
    let s = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("s"), selected, 0.18));

    if draw_self_pill && s > 0.01 {
        let pill_col = lerp_color(
            glass(0.055 * h * panel_alpha),
            with_alpha(accent, (0.15 + 0.03 * h) * panel_alpha),
            s,
        );
        ui.painter()
            .rect_filled(rect, CornerRadius::same(10), pill_col);
        let bar = Rect::from_center_size(
            pos2(rect.left() + 3.0, rect.center().y),
            vec2(3.0, 18.0 * s),
        );
        ui.painter()
            .rect_filled(bar, CornerRadius::same(2), with_alpha(accent, s * panel_alpha));
    } else if !selected && h > 0.01 {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(10),
            glass(0.055 * h * panel_alpha),
        );
    }

    let icon_center = pos2(rect.left() + 24.0, rect.center().y);
    let icon_col = with_alpha(
        lerp_color(lerp_color(text_secondary(), text_primary(), h), accent, s),
        panel_alpha,
    );

    match tab {
        NavTab::Search => {
            paint_lucide(ui.ctx(), ui.painter(), LUCIDE_SEARCH, icon_center, 18.0, icon_col)
        }
        NavTab::Likes => {
            paint_heart(ui.ctx(), ui.painter(), icon_center, 16.5, selected, icon_col)
        }
        NavTab::Playlists => paint_lucide(
            ui.ctx(),
            ui.painter(),
            LUCIDE_PLAYLISTS,
            icon_center,
            18.0,
            icon_col,
        ),
        NavTab::Queue => {
            paint_lucide(ui.ctx(), ui.painter(), LUCIDE_QUEUE, icon_center, 18.0, icon_col)
        }
        NavTab::Settings => paint_lucide(
            ui.ctx(),
            ui.painter(),
            LUCIDE_SETTINGS,
            icon_center,
            18.0,
            icon_col,
        ),
        // [discover]
        NavTab::Home => paint_lucide(
            ui.ctx(),
            ui.painter(),
            crate::ui::home_view::LUCIDE_HOME,
            icon_center,
            18.0,
            icon_col,
        ),
        // [library]
        NavTab::History => paint_lucide(
            ui.ctx(),
            ui.painter(),
            crate::ui::playlist_picker::LUCIDE_HISTORY,
            icon_center,
            18.0,
            icon_col,
        ),
    }

    if label_alpha > 0.02 {
        let fg = lerp_color(
            lerp_color(text_secondary(), text_primary(), h),
            Color32::WHITE,
            s,
        );
        ui.painter().text(
            pos2(rect.left() + 48.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            if selected { semibold(14.0) } else { regular(14.0) },
            with_alpha(fg, label_alpha),
        );

        if let Some(count) = badge {
            ui.painter().text(
                pos2(rect.right() - 10.0, rect.center().y),
                Align2::RIGHT_CENTER,
                count.to_string(),
                regular(11.5),
                with_alpha(text_muted(), label_alpha),
            );
        }
    }

    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inner_for_window_height(window_h: f32) -> (Rect, Rect) {
        // Player bar takes 90px at bottom; sidebar outer margin is top:10, bottom:6.
        let panel_h = (window_h - 90.0).max(0.0);
        let glass_rect = Rect::from_min_max(
            pos2(10.0, 10.0),
            pos2(243.0, 10.0 + (panel_h - 16.0).max(0.0)),
        );
        let inner = glass_rect.shrink2(vec2(10.0, 12.0));
        (glass_rect, inner)
    }

    #[test]
    fn settings_button_stays_pinned_inside_glass_at_400_440_540_and_760px() {
        for &win_h in &[400.0_f32, 440.0, 512.0, 540.0, 760.0] {
            let (glass_rect, inner) = inner_for_window_height(win_h);
            let clip = glass_rect.shrink(1.5);
            let layout = compute_sidebar_vertical_layout(inner);

            assert_eq!(layout.settings_rect.height(), 40.0, "win_h={win_h}");
            assert!(
                layout.settings_rect.top() >= clip.top()
                    && layout.settings_rect.bottom() <= clip.bottom(),
                "Settings clipped at win_h={win_h}: settings={:?}, clip={:?}",
                layout.settings_rect,
                clip
            );
            assert!(
                layout.middle_rect.bottom() < layout.footer_divider_y,
                "Middle rect overlapped footer divider at win_h={win_h}"
            );
            assert!(
                layout.footer_divider_y < layout.settings_rect.top(),
                "Footer divider overlapped Settings row at win_h={win_h}"
            );
        }
    }

    #[test]
    fn sidebar_middle_scrolls_at_440px_and_hides_playlists_when_tight() {
        let (_, inner_440) = inner_for_window_height(440.0);
        let layout_440 = compute_sidebar_vertical_layout(inner_440);
        let (scroll_440, playlists_440, _) =
            sidebar_middle_metrics(layout_440.middle_rect.height(), 4.0);
        assert!(scroll_440, "440px window must enable nav ScrollArea");
        assert!(!playlists_440, "440px window must hide PLAYLISTS section");

        // Tight intermediate height (~520px): all 6 nav rows fit without scroll,
        // but remaining height below primary nav is < 56px so PLAYLISTS hides cleanly.
        let (_, inner_520) = inner_for_window_height(520.0);
        let layout_520 = compute_sidebar_vertical_layout(inner_520);
        let (scroll_520, playlists_520, rem_520) =
            sidebar_middle_metrics(layout_520.middle_rect.height(), 4.0);
        assert!(!scroll_520);
        assert!(rem_520 < SIDEBAR_PLAYLISTS_MIN_H);
        assert!(!playlists_520);

        // Standard 720p+ height: no nav scroll needed and PLAYLISTS section is shown.
        let (_, inner_720) = inner_for_window_height(720.0);
        let layout_720 = compute_sidebar_vertical_layout(inner_720);
        let (scroll_720, playlists_720, rem_720) =
            sidebar_middle_metrics(layout_720.middle_rect.height(), 4.0);
        assert!(!scroll_720);
        assert!(rem_720 >= SIDEBAR_PLAYLISTS_MIN_H);
        assert!(playlists_720);
    }

    #[test]
    fn effective_sidebar_collapsed_auto_rails_narrow_windows_non_destructively() {
        let user_pref = false;
        assert!(effective_sidebar_collapsed(user_pref, 640.0));
        assert!(effective_sidebar_collapsed(user_pref, 859.5));
        assert!(!effective_sidebar_collapsed(user_pref, 860.0));
        assert!(!effective_sidebar_collapsed(user_pref, 1280.0));
        assert!(effective_sidebar_collapsed(true, 1280.0));
    }
}
