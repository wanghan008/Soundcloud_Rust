use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicU8, Ordering};

use egui::{
    Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Stroke,
    Visuals,
};

use crate::config::{AccentMode, ThemeStyle};

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(
        ((r as u16 * a as u16 + 127) / 255) as u8,
        ((g as u16 * a as u16 + 127) / 255) as u8,
        ((b as u16 * a as u16 + 127) / 255) as u8,
        a,
    )
}

// ── Studio OLED Dark & Refined Smoked Surfaces ────────────────────────────────
pub const BG_BASE: Color32 = Color32::from_rgb(7, 8, 12);
pub const GLASS_MODAL: Color32 = rgba(14, 16, 24, 246);
pub const GLASS_INPUT: Color32 = rgba(255, 255, 255, 13);

pub const ACCENT: Color32 = Color32::from_rgb(255, 90, 31);
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(248, 250, 252);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(163, 174, 191);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(118, 130, 150);

pub const GREEN_GO: Color32 = Color32::from_rgb(52, 211, 153);
pub const AMBER_PREVIEW: Color32 = Color32::from_rgb(251, 191, 36);
pub const ERROR_RED: Color32 = Color32::from_rgb(248, 113, 113);
static ACTIVE_THEME: AtomicU8 = AtomicU8::new(0);

fn active_theme_id() -> u8 { ACTIVE_THEME.load(Ordering::Relaxed) }
fn theme_is_light() -> bool { matches!(active_theme_id(), 1 | 2) }

pub fn text_primary() -> Color32 {
    match active_theme_id() {
        1 => Color32::from_rgb(30, 35, 45), 2 => Color32::from_rgb(64, 55, 43),
        3 => Color32::from_rgb(235, 243, 255), 4 => Color32::from_rgb(246, 237, 255),
        5 => Color32::from_rgb(231, 246, 235), _ => Color32::from_rgb(248, 250, 252),
    }
}
pub fn text_secondary() -> Color32 {
    match active_theme_id() {
        1 => Color32::from_rgb(83, 92, 106), 2 => Color32::from_rgb(105, 94, 77),
        3 => Color32::from_rgb(166, 190, 220), 4 => Color32::from_rgb(196, 177, 218),
        5 => Color32::from_rgb(169, 199, 177), _ => Color32::from_rgb(163, 174, 191),
    }
}
pub fn text_muted() -> Color32 {
    match active_theme_id() {
        1 => Color32::from_rgb(112, 120, 132), 2 => Color32::from_rgb(130, 118, 99),
        3 => Color32::from_rgb(125, 151, 184), 4 => Color32::from_rgb(151, 132, 174),
        5 => Color32::from_rgb(130, 160, 139), _ => Color32::from_rgb(118, 130, 150),
    }
}
pub fn bg_base() -> Color32 {
    theme_background(match active_theme_id() {
        1 => ThemeStyle::PureWhite, 2 => ThemeStyle::WarmLight, 3 => ThemeStyle::DeepBlue,
        4 => ThemeStyle::Purple, 5 => ThemeStyle::Forest, _ => ThemeStyle::OledDark,
    })
}
pub fn glass_modal() -> Color32 {
    match active_theme_id() {
        1 => Color32::from_rgb(255, 255, 255), 2 => Color32::from_rgb(250, 247, 239),
        3 => Color32::from_rgb(23, 40, 62), 4 => Color32::from_rgb(45, 32, 61),
        5 => Color32::from_rgb(28, 47, 36), _ => GLASS_MODAL,
    }
}
pub fn glass_input() -> Color32 {
    if theme_is_light() { Color32::from_black_alpha(10) } else { GLASS_INPUT }
}


pub const RADIUS_PANEL: CornerRadius = CornerRadius::same(18);
pub const RADIUS_CARD: CornerRadius = CornerRadius::same(14);
pub const RADIUS_ROW: CornerRadius = CornerRadius::same(10);

pub fn theme_background(theme: ThemeStyle) -> Color32 {
    match theme {
        ThemeStyle::OledDark => Color32::from_rgb(7, 8, 12),
        ThemeStyle::PureWhite => Color32::from_rgb(248, 249, 251),
        ThemeStyle::WarmLight => Color32::from_rgb(244, 239, 228),
        ThemeStyle::DeepBlue => Color32::from_rgb(13, 25, 43),
        ThemeStyle::Purple => Color32::from_rgb(30, 21, 43),
        ThemeStyle::Forest => Color32::from_rgb(17, 31, 24),
    }
}

pub fn glass(alpha: f32) -> Color32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    if theme_is_light() { Color32::from_black_alpha(a) } else { Color32::from_white_alpha(a) }
}

pub fn shade(alpha: f32) -> Color32 {
    Color32::from_black_alpha((alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
}

pub fn with_alpha(c: Color32, alpha: f32) -> Color32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn resolve_accent(mode: AccentMode, extracted: Option<Color32>) -> Color32 {
    match mode.fixed_rgb() {
        Some([r, g, b]) => Color32::from_rgb(r, g, b),
        None => extracted.unwrap_or(ACCENT),
    }
}

/// Smoothly interpolates colors and guarantees exact convergence (prevents u8 fixed-point stalls).
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let step = |x: u8, y: u8| -> u8 {
        let diff = y as i16 - x as i16;
        if diff.abs() <= 1 {
            return y;
        }
        let next = (x as f32 + diff as f32 * t).round() as i16;
        if next == x as i16 {
            (x as i16 + diff.signum()).clamp(0, 255) as u8
        } else {
            next.clamp(0, 255) as u8
        }
    };
    Color32::from_rgba_unmultiplied(
        step(a.r(), b.r()),
        step(a.g(), b.g()),
        step(a.b(), b.b()),
        step(a.a(), b.a()),
    )
}

pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

pub fn anim_bool(ctx: &egui::Context, id: egui::Id, on: bool, secs: f32) -> f32 {
    ctx.animate_bool_with_time(id, on, secs)
}

/// Interactive spring scale factor (precision micro-lift on hover, subtle press).
pub fn spring_scale(ctx: &egui::Context, id: egui::Id, hovered: bool, pressed: bool) -> f32 {
    let h = ease_out_cubic(anim_bool(ctx, id.with("sp_h"), hovered, 0.14));
    let p = ease_out_cubic(anim_bool(ctx, id.with("sp_p"), pressed, 0.08));
    1.0 + 0.025 * h - 0.045 * p
}

static SEMIBOLD_FAMILY: OnceLock<FontFamily> = OnceLock::new();
static BOLD_FAMILY: OnceLock<FontFamily> = OnceLock::new();

fn semibold_family() -> FontFamily {
    SEMIBOLD_FAMILY
        .get_or_init(|| FontFamily::Name(Arc::from("semibold")))
        .clone()
}

fn bold_family() -> FontFamily {
    BOLD_FAMILY
        .get_or_init(|| FontFamily::Name(Arc::from("bold")))
        .clone()
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, semibold_family())
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

pub fn apply_theme(ctx: &egui::Context, theme: ThemeStyle) {
    let theme_id = match theme { ThemeStyle::OledDark => 0, ThemeStyle::PureWhite => 1, ThemeStyle::WarmLight => 2, ThemeStyle::DeepBlue => 3, ThemeStyle::Purple => 4, ThemeStyle::Forest => 5 };
    ACTIVE_THEME.store(theme_id, Ordering::Relaxed);
    load_system_fonts(ctx);

    let mut style = (*ctx.style()).clone();
    let light = matches!(theme, ThemeStyle::PureWhite | ThemeStyle::WarmLight);
    let (bg, surface, input, primary, secondary, accent) = match theme {
        ThemeStyle::OledDark => (Color32::from_rgb(7, 8, 12), Color32::from_rgb(14, 16, 24), Color32::from_rgb(35, 38, 46), Color32::from_rgb(248, 250, 252), Color32::from_rgb(163, 174, 191), ACCENT),
        ThemeStyle::PureWhite => (Color32::from_rgb(248, 249, 251), Color32::WHITE, Color32::from_rgb(235, 238, 243), Color32::from_rgb(30, 35, 45), Color32::from_rgb(83, 92, 106), Color32::from_rgb(245, 95, 45)),
        ThemeStyle::WarmLight => (Color32::from_rgb(244, 239, 228), Color32::from_rgb(250, 247, 239), Color32::from_rgb(235, 228, 214), Color32::from_rgb(64, 55, 43), Color32::from_rgb(105, 94, 77), Color32::from_rgb(184, 112, 58)),
        ThemeStyle::DeepBlue => (Color32::from_rgb(13, 25, 43), Color32::from_rgb(23, 40, 62), Color32::from_rgb(33, 54, 79), Color32::from_rgb(235, 243, 255), Color32::from_rgb(166, 190, 220), Color32::from_rgb(77, 163, 255)),
        ThemeStyle::Purple => (Color32::from_rgb(30, 21, 43), Color32::from_rgb(45, 32, 61), Color32::from_rgb(60, 44, 78), Color32::from_rgb(246, 237, 255), Color32::from_rgb(196, 177, 218), Color32::from_rgb(183, 125, 255)),
        ThemeStyle::Forest => (Color32::from_rgb(17, 31, 24), Color32::from_rgb(28, 47, 36), Color32::from_rgb(40, 62, 48), Color32::from_rgb(231, 246, 235), Color32::from_rgb(169, 199, 177), Color32::from_rgb(86, 190, 125)),
    };
    let mut visuals = if light { Visuals::light() } else { Visuals::dark() };
    visuals.dark_mode = !light;
    visuals.override_text_color = Some(primary);
    visuals.weak_text_color = Some(secondary);
    visuals.panel_fill = bg;
    visuals.window_fill = surface;
    visuals.faint_bg_color = input;
    visuals.extreme_bg_color = surface;
    visuals.text_edit_bg_color = Some(input);
    visuals.code_bg_color = input;
    visuals.window_corner_radius = RADIUS_PANEL;
    visuals.menu_corner_radius = RADIUS_CARD;
    visuals.window_stroke = Stroke::new(1.0, if light { Color32::from_black_alpha(24) } else { with_alpha(Color32::WHITE, 0.08) });
    visuals.interact_cursor = Some(CursorIcon::PointingHand);
    visuals.selection.bg_fill = with_alpha(accent, 0.28);
    visuals.selection.stroke = Stroke::new(1.0, accent);
    visuals.hyperlink_color = accent;
    visuals.warn_fg_color = accent;
    visuals.error_fg_color = ERROR_RED;

    let subtle = if light { Color32::from_black_alpha(12) } else { with_alpha(Color32::WHITE, 0.055) };
    let subtle_hover = if light { Color32::from_black_alpha(22) } else { with_alpha(Color32::WHITE, 0.10) };
    let outline = if light { Color32::from_black_alpha(24) } else { with_alpha(Color32::WHITE, 0.07) };
    visuals.widgets.noninteractive.bg_fill = subtle;
    visuals.widgets.noninteractive.weak_bg_fill = subtle;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, outline);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, primary);
    visuals.widgets.noninteractive.corner_radius = RADIUS_ROW;
    visuals.widgets.inactive.bg_fill = subtle;
    visuals.widgets.inactive.weak_bg_fill = subtle;
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, primary);
    visuals.widgets.inactive.corner_radius = RADIUS_ROW;
    visuals.widgets.hovered.bg_fill = subtle_hover;
    visuals.widgets.hovered.weak_bg_fill = subtle_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, outline);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, primary);
    visuals.widgets.hovered.corner_radius = RADIUS_ROW;
    visuals.widgets.hovered.expansion = 0.0;
    visuals.widgets.active.bg_fill = accent;
    visuals.widgets.active.weak_bg_fill = accent;
    visuals.widgets.active.bg_stroke = Stroke::NONE;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.corner_radius = RADIUS_ROW;
    visuals.widgets.active.expansion = 0.0;
    visuals.widgets.open.bg_fill = subtle_hover;
    visuals.widgets.open.weak_bg_fill = subtle_hover;
    visuals.widgets.open.corner_radius = RADIUS_ROW;

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(14.0, 8.0);
    style.spacing.window_margin = egui::Margin::same(16);
    style.spacing.scroll.bar_width = 5.0;
    style.spacing.scroll.floating = true;
    style.spacing.scroll.floating_allocated_width = 0.0;
    ctx.set_style(style);
}

// Keep one CJK fallback even on low-spec machines; 32 MiB is the upper bound.
const POTATO_MAX_CJK_FONT_BYTES: u64 = 32 * 1024 * 1024;

pub(crate) fn resolve_windows_fonts_dir_from_vars(
    windir: Option<&OsStr>,
    system_root: Option<&OsStr>,
) -> PathBuf {
    let chosen = windir
        .filter(|v| !v.is_empty())
        .or_else(|| system_root.filter(|v| !v.is_empty()));
    let root = match chosen {
        Some(os) => match os.to_str() {
            Some(s) => {
                let trimmed = s.trim_end_matches(['/', '\\']);
                if trimmed.is_empty() {
                    PathBuf::from(r"C:\Windows")
                } else if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
                    PathBuf::from(format!(r"{trimmed}\"))
                } else {
                    PathBuf::from(trimmed)
                }
            }
            None => PathBuf::from(os),
        },
        None => PathBuf::from(r"C:\Windows"),
    };
    root.join("Fonts")
}

pub(crate) fn resolve_windows_fonts_dir() -> PathBuf {
    let windir = std::env::var_os("WINDIR").or_else(|| std::env::var_os("windir"));
    let sysroot = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("SYSTEMROOT"));
    resolve_windows_fonts_dir_from_vars(windir.as_deref(), sysroot.as_deref())
}

enum FontLoadResult {
    Loaded(PathBuf),
    ReusedExisting,
    Missing,
}

fn try_insert_font_candidates(
    defs: &mut FontDefinitions,
    key: &str,
    candidates: &[PathBuf],
    max_bytes: Option<u64>,
    reuse_if_same_as: Option<&Path>,
) -> FontLoadResult {
    for path in candidates {
        if let Some(max_len) = max_bytes {
            let Ok(meta) = std::fs::metadata(path) else {
                continue;
            };
            if !meta.is_file() || meta.len() > max_len {
                continue;
            }
        }
        if let Some(existing) = reuse_if_same_as {
            if path == existing && path.is_file() {
                return FontLoadResult::ReusedExisting;
            }
        }
        if let Ok(bytes) = std::fs::read(path) {
            defs.font_data
                .insert(key.to_string(), FontData::from_owned(bytes).into());
            return FontLoadResult::Loaded(path.clone());
        }
    }
    FontLoadResult::Missing
}

pub(crate) fn build_font_definitions_with_roots(
    win_fonts_dir: &Path,
    include_unix_paths: bool,
    potato_hardware: bool,
) -> FontDefinitions {
    let mut defs = FontDefinitions::default();

    let mut reg_candidates = vec![
        win_fonts_dir.join("Inter-Regular.ttf"),
        win_fonts_dir.join("SegUIVar.ttf"),
        win_fonts_dir.join("segoeui.ttf"),
        win_fonts_dir.join("arial.ttf"),
        win_fonts_dir.join("tahoma.ttf"),
        win_fonts_dir.join("micross.ttf"),
    ];
    if include_unix_paths {
        reg_candidates.extend([
            PathBuf::from("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/opentype/noto/NotoSans-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/noto/NotoSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/liberation/LiberationSans-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
            PathBuf::from("/usr/share/fonts/TTF/DejaVuSans.ttf"),
        ]);
    }

    let mut semi_candidates = vec![
        win_fonts_dir.join("Inter-SemiBold.ttf"),
        win_fonts_dir.join("seguisb.ttf"),
        win_fonts_dir.join("arialbd.ttf"),
        win_fonts_dir.join("tahomabd.ttf"),
    ];
    if include_unix_paths {
        semi_candidates.extend([
            PathBuf::from("/usr/share/fonts/truetype/noto/NotoSans-Medium.ttf"),
            PathBuf::from("/usr/share/fonts/noto/NotoSans-Medium.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/ubuntu/Ubuntu-M.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf"),
            PathBuf::from("/usr/share/fonts/liberation/LiberationSans-Bold.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
            PathBuf::from("/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"),
        ]);
    }

    let has_reg = matches!(
        try_insert_font_candidates(&mut defs, "ui_regular", &reg_candidates, None, None),
        FontLoadResult::Loaded(_)
    );
    let semi_path = match try_insert_font_candidates(
        &mut defs,
        "ui_semibold",
        &semi_candidates,
        None,
        None,
    ) {
        FontLoadResult::Loaded(p) => Some(p),
        _ => None,
    };
    let has_semi = semi_path.is_some();

    // Always try lightweight symbol font (~1–2.5 MB) so "♪", "♫", arrows, and stars never show □.
    let mut symbol_candidates = vec![win_fonts_dir.join("seguisym.ttf")];
    if include_unix_paths {
        symbol_candidates.extend([
            PathBuf::from("/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/noto/NotoSansSymbols-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/noto/NotoSansSymbols-Regular.ttf"),
        ]);
    }
    let has_symbols = matches!(
        try_insert_font_candidates(&mut defs, "ui_symbols", &symbol_candidates, None, None),
        FontLoadResult::Loaded(_)
    );

    // Load exactly one CJK fallback and prefer Simplified-Chinese fonts first.
    // Previously Japanese fonts were selected before Microsoft YaHei, and low-spec mode
    // skipped all large CJK collections, leaving Chinese UI strings without glyphs.
    let mut cjk_candidates = vec![
        win_fonts_dir.join("msyh.ttc"),
        win_fonts_dir.join("simhei.ttf"),
        win_fonts_dir.join("simsun.ttc"),
        win_fonts_dir.join("Deng.ttf"),
        win_fonts_dir.join("malgun.ttf"),
    ];
    if include_unix_paths {
        cjk_candidates.extend([
            PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJKsc-Regular.otf"),
            PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf"),
        ]);
    }
    // Japanese fonts are secondary fallbacks for systems without a Chinese font.
    cjk_candidates.extend([
        win_fonts_dir.join("YuGothR.ttc"),
        win_fonts_dir.join("msgothic.ttc"),
    ]);
    let cjk_max_bytes = Some(POTATO_MAX_CJK_FONT_BYTES);
    let has_cjk = matches!(
        try_insert_font_candidates(&mut defs, "ui_cjk", &cjk_candidates, cjk_max_bytes, None),
        FontLoadResult::Loaded(_)
    );

    if has_reg {
        let mut bold_candidates = vec![
            win_fonts_dir.join("Inter-Bold.ttf"),
            win_fonts_dir.join("segoeuib.ttf"),
            win_fonts_dir.join("arialbd.ttf"),
            win_fonts_dir.join("tahomabd.ttf"),
        ];
        if include_unix_paths {
            bold_candidates.extend([
                PathBuf::from("/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf"),
                PathBuf::from("/usr/share/fonts/noto/NotoSans-Bold.ttf"),
                PathBuf::from("/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf"),
                PathBuf::from("/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf"),
                PathBuf::from("/usr/share/fonts/liberation/LiberationSans-Bold.ttf"),
                PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
                PathBuf::from("/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"),
            ]);
        }
        let bold_res = try_insert_font_candidates(
            &mut defs,
            "ui_bold",
            &bold_candidates,
            None,
            semi_path.as_deref(),
        );

        // Drop unused built-in Latin/Mono TTFs (`Ubuntu-Light`, `Hack`) while preserving
        // egui's built-in static `"emoji-icon-font"` + `"NotoEmoji-Regular"` at the tail.
        defs.font_data.retain(|k, _| {
            matches!(
                k.as_str(),
                "ui_regular"
                    | "ui_semibold"
                    | "ui_bold"
                    | "ui_symbols"
                    | "ui_cjk"
                    | "emoji-icon-font"
                    | "NotoEmoji-Regular"
            )
        });

        let mut tail_fallbacks = Vec::with_capacity(4);
        if has_symbols {
            tail_fallbacks.push("ui_symbols".to_string());
        }
        if has_cjk {
            tail_fallbacks.push("ui_cjk".to_string());
        }
        if defs.font_data.contains_key("emoji-icon-font") {
            tail_fallbacks.push("emoji-icon-font".to_string());
        }
        if defs.font_data.contains_key("NotoEmoji-Regular") {
            tail_fallbacks.push("NotoEmoji-Regular".to_string());
        }

        let mut reg_chain = vec!["ui_regular".to_string()];
        reg_chain.extend(tail_fallbacks.iter().cloned());

        let mut semi_chain = Vec::with_capacity(2 + tail_fallbacks.len());
        if has_semi {
            semi_chain.push("ui_semibold".to_string());
        }
        semi_chain.push("ui_regular".to_string());
        semi_chain.extend(tail_fallbacks.iter().cloned());

        let mut bold_chain = Vec::with_capacity(2 + tail_fallbacks.len());
        match bold_res {
            FontLoadResult::Loaded(_) => bold_chain.push("ui_bold".to_string()),
            FontLoadResult::ReusedExisting | FontLoadResult::Missing => {
                if has_semi {
                    bold_chain.push("ui_semibold".to_string());
                }
            }
        }
        bold_chain.push("ui_regular".to_string());
        bold_chain.extend(tail_fallbacks);

        defs.families
            .insert(FontFamily::Proportional, reg_chain.clone());
        defs.families.insert(FontFamily::Monospace, reg_chain);
        defs.families.insert(semibold_family(), semi_chain);
        defs.families.insert(bold_family(), bold_chain);
    } else {
        let mut default_prop = defs
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        if has_symbols && !default_prop.iter().any(|f| f == "ui_symbols") {
            default_prop.push("ui_symbols".to_string());
        }
        if has_cjk && !default_prop.iter().any(|f| f == "ui_cjk") {
            default_prop.push("ui_cjk".to_string());
        }
        defs.families
            .insert(FontFamily::Proportional, default_prop.clone());
        defs.families
            .insert(semibold_family(), default_prop.clone());
        defs.families.insert(bold_family(), default_prop);
    }

    defs
}

fn load_system_fonts(ctx: &egui::Context) {
    let win_fonts = resolve_windows_fonts_dir();
    let potato = crate::platform::runner::is_detected_potato_hardware();
    let defs = build_font_definitions_with_roots(&win_fonts, true, potato);
    ctx.set_fonts(defs);
}

pub fn format_duration_ms(ms: u64) -> String {
    format_duration_secs(ms as f64 / 1000.0)
}

pub fn format_duration_secs(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return "0:00".to_string();
    }
    let total = secs.round() as u64;
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let rem_secs = total % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{rem_secs:02}")
    } else {
        format!("{mins}:{rem_secs:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lerp_color_converges_to_exact_target() {
        let mut cur = Color32::from_rgb(255, 85, 0);
        let target = Color32::from_rgb(40, 190, 255);
        for _ in 0..300 {
            cur = lerp_color(cur, target, 0.10);
            if cur == target {
                break;
            }
        }
        assert_eq!(cur, target, "lerp_color must never stall before reaching target");
    }

    #[test]
    fn semibold_and_bold_reuse_cached_arc_str() {
        let s1 = semibold(13.0);
        let s2 = semibold(18.0);
        match (&s1.family, &s2.family) {
            (FontFamily::Name(a), FontFamily::Name(b)) => {
                assert!(Arc::ptr_eq(a, b), "semibold() must reuse the cached Arc<str>");
                assert_eq!(&**a, "semibold");
            }
            _ => panic!("expected FontFamily::Name for semibold"),
        }

        let b1 = bold(14.0);
        let b2 = bold(22.0);
        match (&b1.family, &b2.family) {
            (FontFamily::Name(a), FontFamily::Name(b)) => {
                assert!(Arc::ptr_eq(a, b), "bold() must reuse the cached Arc<str>");
                assert_eq!(&**a, "bold");
            }
            _ => panic!("expected FontFamily::Name for bold"),
        }
    }

    #[test]
    fn windows_fonts_dir_resolves_windir_systemroot_and_default() {
        let p_windir = resolve_windows_fonts_dir_from_vars(
            Some(OsStr::new(r"D:\WinTiny10\")),
            Some(OsStr::new(r"C:\Windows")),
        );
        assert_eq!(p_windir, PathBuf::from(r"D:\WinTiny10").join("Fonts"));

        let p_sysroot =
            resolve_windows_fonts_dir_from_vars(Some(OsStr::new("")), Some(OsStr::new(r"E:\Win11")));
        assert_eq!(p_sysroot, PathBuf::from(r"E:\Win11").join("Fonts"));

        let p_default = resolve_windows_fonts_dir_from_vars(None, None);
        assert_eq!(p_default, PathBuf::from(r"C:\Windows").join("Fonts"));
    }

    #[test]
    fn font_fallback_supports_tiny10_symbols_emojis_and_cjk_on_low_spec() {
        let tmp = std::env::temp_dir().join(format!(
            "motly_font_fallback_test_{}_{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("create temp font dir");

        // Simulate Tiny10/Wine without segoeui.ttf or malgun.ttf, having tahoma.ttf,
        // tahomabd.ttf, seguisym.ttf, and a heavy msgothic.ttc collection.
        std::fs::write(tmp.join("tahoma.ttf"), b"FAKE_TAHOMA").unwrap();
        std::fs::write(tmp.join("tahomabd.ttf"), b"FAKE_TAHOMA_BOLD").unwrap();
        std::fs::write(tmp.join("seguisym.ttf"), b"FAKE_SEGUISYM").unwrap();
        std::fs::write(tmp.join("msgothic.ttc"), b"FAKE_MSGOTHIC_TTC").unwrap();

        // 1. Low-spec hardware still loads one available CJK font.
        let potato_defs = build_font_definitions_with_roots(&tmp, false, true);
        assert!(potato_defs.font_data.contains_key("ui_regular"));
        assert!(potato_defs.font_data.contains_key("ui_semibold"));
        assert!(
            !potato_defs.font_data.contains_key("ui_bold"),
            "ui_bold should reuse ui_semibold when both resolve to tahomabd.ttf"
        );
        assert!(potato_defs.font_data.contains_key("ui_symbols"));
        assert!(
            potato_defs.font_data.contains_key("ui_cjk"),
            "Chinese fallback must remain enabled on low-spec hardware"
        );
        assert!(potato_defs.font_data.contains_key("emoji-icon-font"));
        assert!(potato_defs.font_data.contains_key("NotoEmoji-Regular"));
        assert!(!potato_defs.font_data.contains_key("Ubuntu-Light"));

        for fam in [FontFamily::Proportional, semibold_family(), bold_family()] {
            let chain = potato_defs.families.get(&fam).expect("family chain present");
            assert!(chain.contains(&"ui_regular".to_string()));
            assert!(chain.contains(&"ui_symbols".to_string()));
            assert!(chain.contains(&"emoji-icon-font".to_string()));
            assert!(chain.contains(&"NotoEmoji-Regular".to_string()));
        }

        // 2. Normal hardware also loads the CJK fallback into the font family chain.
        let desktop_defs = build_font_definitions_with_roots(&tmp, false, false);
        assert!(desktop_defs.font_data.contains_key("ui_cjk"));
        let prop_chain = desktop_defs
            .families
            .get(&FontFamily::Proportional)
            .expect("proportional chain");
        assert!(prop_chain.contains(&"ui_cjk".to_string()));

        // 3. Compact Korean font remains a fallback when no Chinese font is installed.
        std::fs::write(tmp.join("malgun.ttf"), b"FAKE_MALGUN_COMPACT").unwrap();
        let malgun_defs = build_font_definitions_with_roots(&tmp, false, true);
        assert_eq!(
            malgun_defs
                .font_data
                .get("ui_cjk")
                .map(|d| d.font.as_ref()),
            Some(b"FAKE_MALGUN_COMPACT".as_slice())
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
