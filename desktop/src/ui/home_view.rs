//! [discover] Home tab (Your Stream + Charts + Spotify & YouTube Importer) and the Search
//! page's Playlists & Albums mode / opened-playlist detail. Reuses the shared `track_row`,
//! `playlist_card` and `render_playlist_detail` widgets so rows behave identically everywhere.

use egui::{
    vec2, Color32, CornerRadius, CursorIcon, Id, Margin, Rect, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, Vec2, ViewportCommand,
};

use crate::api::discover::{is_resolvable_music_url, ChartKind, CHART_GENRES};
use crate::api::external_import::{imp_tr, imported_playlist_platform, ExternalPlatform};
use crate::api::smart_radio::format_home_hero_subtitle;
use crate::artwork::ArtworkCache;
use crate::i18n::{back_to_tip, dtr, tr, tracks_count, Language};
use crate::library::strings::lib_tr;
use crate::library::{push_ui_action, LibraryUiAction};
use crate::models::{Playlist, SearchMode, SearchSource, Track};
use crate::ui::discover::{DiscoverState, HomeSection};
use crate::ui::icons::{paint_lucide, LUCIDE_CHEVRON_LEFT, LUCIDE_REFRESH};
use crate::ui::main_view::MainViewAction;
use crate::ui::theme::{
    anim_bool, bold, ease_out_cubic, glass, regular, semibold, with_alpha, ERROR_RED, GREEN_GO,
    text_muted, text_primary, text_secondary,
};
use crate::ui::widgets::{
    chip_toggle, empty_state, paint_artwork, paint_liquid_glass_card, paint_spinner, pill_button,
    playlist_card, render_playlist_detail, soft_shadow, track_row, virtual_rows_begin,
    virtual_rows_end,
};

/// Lucide `house` icon for the sidebar Home destination.
pub const LUCIDE_HOME: &str = "M3 9l9-7 9 7v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM9 22V12h6v10";
/// Lucide `radio` icon for the Home Smart Radio hero banner.
pub const LUCIDE_RADIO: &str = "M12 10a2 2 0 1 0 0 4a2 2 0 1 0 0-4zM8.46 8.46a5 5 0 0 0 0 7.07M15.54 8.46a5 5 0 0 1 0 7.07M4.93 4.93a10 10 0 0 0 0 14.14M19.07 4.93a10 10 0 0 1 0 14.14";
/// Lucide `link-2` icon for the Spotify & YouTube importer card.
pub const LUCIDE_LINK_IMPORT: &str =
    "M9 17H7A5 5 0 0 1 7 7h2M15 7h2a5 5 0 1 1 0 10h-2M8 12h8";

pub struct HomeViewProps<'a> {
    pub state: &'a mut DiscoverState,
    pub signed_in: bool,
    pub can_stream: bool,
    pub current_id: Option<u64>,
    pub is_playing: bool,
    pub compact: bool,
    pub artwork: &'a mut ArtworkCache,
    pub accent: Color32,
    pub time: f64,
    pub lang: Language,
}

pub struct SearchDiscoverProps<'a> {
    pub state: &'a DiscoverState,
    pub mode: &'a mut SearchMode,
    pub source: &'a mut SearchSource, // [ytm-search]
    pub busy: bool,
    pub error: Option<&'a str>,
    pub current_id: Option<u64>,
    pub is_playing: bool,
    pub compact: bool,
    pub artwork: &'a mut ArtworkCache,
    pub accent: Color32,
    pub time: f64,
    pub lang: Language,
}

/// Shared per-row presentation settings.
struct RowStyle {
    current_id: Option<u64>,
    is_playing: bool,
    compact: bool,
    accent: Color32,
    time: f64,
    lang: Language,
}

fn centered_spinner(ui: &mut Ui, time: f64, accent: Color32) {
    ui.add_space(48.0);
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
        paint_spinner(ui.painter(), r.center(), 11.0, time, accent);
    });
}

fn error_label(ui: &mut Ui, err: &str) {
    ui.label(egui::RichText::new(err).font(regular(13.0)).color(ERROR_RED));
    ui.add_space(6.0);
}

/// [smart-radio] Studio tonal "Smart Radio For You" hero card on the Home tab.
fn render_smart_radio_hero(
    ui: &mut Ui,
    state: &DiscoverState,
    accent: Color32,
    time: f64,
    lang: Language,
    action: &mut MainViewAction,
) {
    let d = dtr(lang);
    let subtitle = format_home_hero_subtitle(lang, state.taste_summary);
    let busy = state.smart_mix_busy;

    egui::Frame::NONE
        .fill(Color32::TRANSPARENT)
        .inner_margin(Margin::symmetric(18, 14))
        .show(ui, |ui| {
            let card_rect = ui.max_rect().expand2(vec2(18.0, 14.0));
            let hovered = ui.rect_contains_pointer(card_rect);
            let hover_t = ease_out_cubic(anim_bool(
                ui.ctx(),
                Id::new("motly_smart_radio_hero"),
                hovered,
                0.18,
            ));
            paint_liquid_glass_card(ui.painter(), card_rect, 16, hover_t, Some(accent));
            ui.set_width(ui.available_width());

            ui.horizontal(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::hover());
                ui.painter().rect_filled(
                    icon_rect,
                    CornerRadius::same(12),
                    with_alpha(accent, 0.16 + 0.06 * hover_t),
                );
                ui.painter().rect_stroke(
                    icon_rect,
                    CornerRadius::same(12),
                    Stroke::new(1.0_f32, with_alpha(accent, 0.34)),
                    StrokeKind::Inside,
                );
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_RADIO,
                    icon_rect.center(),
                    20.0,
                    accent,
                );

                ui.add_space(6.0);
                let text_max_w = (ui.available_width() - 190.0).max(150.0);
                ui.vertical(|ui| {
                    ui.set_max_width(text_max_w);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(
                            egui::RichText::new(d.smart_hero_title)
                                .font(bold(16.5))
                                .color(text_primary()),
                        );
                        egui::Frame::NONE
                            .fill(with_alpha(accent, 0.16))
                            .stroke(Stroke::new(1.0_f32, with_alpha(accent, 0.32)))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(8, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(d.smart_hero_badge)
                                        .font(semibold(10.5))
                                        .color(accent),
                                );
                            });
                    });
                    ui.add_space(3.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(subtitle)
                                .font(regular(12.5))
                                .color(text_secondary()),
                        )
                        .wrap(),
                    );
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn_label = if busy {
                        d.building_smart_mix_btn
                    } else {
                        d.start_smart_mix_btn
                    };
                    if pill_button(ui, btn_label, !busy, accent).clicked() && !busy {
                        action.discover.start_smart_mix = true;
                    }
                    if busy {
                        let (sr, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                        paint_spinner(ui.painter(), sr.center(), 7.0, time, accent);
                    }
                });
            });
        });
}

/// [spotify-yt-import] Renders the Spotify / YouTube / YouTube Music quick-import bar + saved playlists grid.
fn render_imported_section(
    ui: &mut Ui,
    state: &mut DiscoverState,
    artwork: &mut ArtworkCache,
    accent: Color32,
    time: f64,
    lang: Language,
    action: &mut MainViewAction,
) {
    let imp = imp_tr(lang);
    let busy = state.import_busy;

    // Catch deferred 1-click clipboard paste (`ViewportCommand::RequestPaste`)
    if state.pending_clipboard_import {
        let pasted = ui.input(|i| {
            i.events.iter().find_map(|ev| match ev {
                egui::Event::Paste(text) => Some(text.trim().to_string()),
                _ => None,
            })
        });
        if let Some(clip) = pasted {
            state.pending_clipboard_import = false;
            if is_resolvable_music_url(&clip) {
                state.import_input = clip.clone();
                action.discover.submit_import_url = Some(clip);
            } else {
                action.discover.notify_clipboard_invalid = true;
            }
        }
    }

    egui::Frame::NONE
        .fill(Color32::TRANSPARENT)
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            let card_rect = ui.max_rect().expand2(vec2(14.0, 10.0));
            paint_liquid_glass_card(ui.painter(), card_rect, 14, 0.08, None);
            ui.set_width(ui.available_width());

            ui.horizontal(|ui| {
                let (icon_r, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                ui.painter().rect_filled(
                    icon_r,
                    CornerRadius::same(9),
                    with_alpha(GREEN_GO, 0.16),
                );
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_LINK_IMPORT,
                    icon_r.center(),
                    16.5,
                    GREEN_GO,
                );

                ui.add_space(4.0);
                let right_reserve = 258.0;
                let edit_w = (ui.available_width() - right_reserve).max(140.0);
                let edit_resp = ui.add_sized(
                    vec2(edit_w, 30.0),
                    egui::TextEdit::singleline(&mut state.import_input)
                        .id(Id::new("motly_external_import_input"))
                        .hint_text(imp.import_url_hint)
                        .font(regular(13.0))
                        .frame(false),
                );
                let enter_pressed =
                    edit_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let has_input = !state.import_input.trim().is_empty();
                    let primary_lbl = if busy { imp.importing_btn } else { imp.import_btn };
                    if (pill_button(ui, primary_lbl, !busy, accent).clicked() || enter_pressed)
                        && !busy
                    {
                        if has_input {
                            action.discover.submit_import_url =
                                Some(state.import_input.trim().to_string());
                        } else {
                            state.pending_clipboard_import = true;
                            ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste);
                            ui.ctx().request_repaint();
                        }
                    }
                    if !busy && pill_button(ui, imp.paste_import_btn, false, accent).clicked() {
                        state.pending_clipboard_import = true;
                        ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste);
                        ui.ctx().request_repaint();
                    }
                    if busy {
                        let (sr, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                        paint_spinner(ui.painter(), sr.center(), 7.0, time, accent);
                    }
                });
            });
        });

    ui.add_space(14.0);

    if state.imported_playlists.is_empty() {
        if busy {
            centered_spinner(ui, time, accent);
        } else {
            empty_state(ui, imp.saved_empty_title, imp.saved_empty_sub);
        }
        return;
    }

    ui.label(
        egui::RichText::new(format!(
            "{}  ·  {}",
            imp.saved_section_label,
            state.imported_playlists.len()
        ))
        .font(bold(19.0))
        .color(text_primary()),
    );
    ui.add_space(10.0);

    let saved_pls = &state.imported_playlists;
    ScrollArea::vertical()
        .id_salt("motly_saved_imported_grid")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let gap = 14.0;
            let avail = ui.available_width().max(220.0);
            let cols = ((avail + gap) / 186.0).floor().max(1.0) as usize;
            let card_w =
                ((avail - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(150.0);
            let card_h = card_w + 58.0;
            for chunk in saved_pls.chunks(cols) {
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
                            action.discover.open_playlist = Some(pl.clone());
                        }
                        if c.play {
                            action.discover.play_playlist = Some(pl.clone());
                        }
                    }
                });
                ui.add_space(10.0);
            }
            ui.add_space(20.0);
        });
}

/// [spotify-yt-import] Dedicated playlist detail hero for imported Spotify / YouTube playlists & albums,
/// adding a platform badge + "Save Imported Playlist" / "Saved ✓" + Offline Download + Add to Playlist.
#[allow(clippy::too_many_arguments)]
fn render_imported_playlist_detail(
    ui: &mut Ui,
    back_label: &str,
    pl: &Playlist,
    platform: ExternalPlatform,
    is_saved: bool,
    busy: bool,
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
    let ls = lib_tr(lang);
    let imp = imp_tr(lang);
    let [r, g, b] = platform.badge_rgb();
    let brand_col = Color32::from_rgb(r, g, b);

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
            action.discover.close_playlist = true;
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
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                egui::Frame::NONE
                    .fill(with_alpha(brand_col, 0.18))
                    .stroke(Stroke::new(1.0_f32, with_alpha(brand_col, 0.42)))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(7, 2))
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(platform.badge_label())
                                .font(bold(9.5))
                                .color(brand_col),
                        );
                    });
                ui.label(
                    egui::RichText::new(if pl.is_album {
                        s.album_badge
                    } else {
                        s.playlist_badge
                    })
                    .font(semibold(10.5))
                    .color(text_muted()),
                );
            });
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(&pl.title)
                    .font(bold(24.0))
                    .color(text_primary()),
            );
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(&pl.creator)
                        .font(regular(13.0))
                        .color(text_secondary()),
                );
                ui.label(
                    egui::RichText::new(format!("·  {}", tracks_count(lang, pl.tracks.len())))
                        .font(regular(13.0))
                        .color(text_secondary()),
                );
            });
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                if !pl.tracks.is_empty() {
                    if pill_button(ui, s.play_btn, true, accent).clicked() {
                        action.play_track_in_list = Some((0, pl.tracks.clone()));
                    }
                    if pill_button(ui, s.shuffle_btn, false, accent).clicked() {
                        action.play_shuffled_list = Some(pl.tracks.clone());
                    }
                }
                let (save_lbl, save_tip) = if is_saved {
                    (imp.saved_imported_btn, imp.unsave_imported_tip)
                } else {
                    (imp.save_imported_btn, imp.save_imported_tip)
                };
                if pill_button(ui, save_lbl, is_saved, brand_col)
                    .on_hover_text(save_tip)
                    .clicked()
                {
                    action.discover.toggle_save_imported = Some(pl.clone());
                }
                if !pl.tracks.is_empty() {
                    if pill_button(ui, ls.download_btn, false, accent)
                        .on_hover_text(ls.download_offline)
                        .clicked()
                    {
                        push_ui_action(LibraryUiAction::Pin(pl.tracks.clone()));
                    }
                    if pill_button(ui, imp.sync_to_sc_btn, false, accent)
                        .on_hover_text(imp.sync_to_sc_tip)
                        .clicked()
                    {
                        push_ui_action(LibraryUiAction::AddToPlaylist(pl.tracks.clone()));
                    }
                }
            });
        });
    });

    ui.add_space(16.0);
    if pl.tracks.is_empty() && busy {
        centered_spinner(ui, time, accent);
        return;
    }

    ScrollArea::vertical()
        .id_salt(("motly_imp_pl_tracks", pl.id))
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let rows = virtual_rows_begin(ui, viewport, pl.tracks.len(), compact);
            for (i, t) in pl.tracks.iter().enumerate().skip(rows.start).take(rows.len()) {
                let r = track_row(
                    ui,
                    ("imp_pl_t", pl.id, i, t.id),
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
                    action.play_track_in_list = Some((i, pl.tracks.clone()));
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
            virtual_rows_end(ui, pl.tracks.len(), &rows, compact);
            ui.add_space(20.0);
        });
}

/// Virtualized playable track list with an optional "Load More" footer.
/// Returns `true` when "Load More" was clicked.
#[allow(clippy::too_many_arguments)]
fn track_list(
    ui: &mut Ui,
    salt: &'static str,
    tracks: &[Track],
    has_more: bool,
    busy: bool,
    empty: (&str, &str),
    style: &RowStyle,
    artwork: &mut ArtworkCache,
    action: &mut MainViewAction,
) -> bool {
    if tracks.is_empty() {
        if busy {
            centered_spinner(ui, style.time, style.accent);
        } else {
            empty_state(ui, empty.0, empty.1);
        }
        return false;
    }
    let s = tr(style.lang);
    let mut load_more = false;
    ScrollArea::vertical()
        .id_salt(("motly_home_list", salt))
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let rows = virtual_rows_begin(ui, viewport, tracks.len(), style.compact);
            for (i, t) in tracks.iter().enumerate().skip(rows.start).take(rows.len()) {
                let r = track_row(
                    ui,
                    (salt, i, t.id),
                    i,
                    t,
                    style.current_id == Some(t.id),
                    style.is_playing,
                    false,
                    style.compact,
                    artwork,
                    style.accent,
                    style.time,
                    style.lang,
                );
                if r.play {
                    action.play_track_in_list = Some((i, tracks.to_vec()));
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
            virtual_rows_end(ui, tracks.len(), &rows, style.compact);
            if has_more {
                ui.add_space(12.0);
                ui.vertical_centered(|ui| {
                    if pill_button(ui, if busy { s.loading } else { s.load_more }, false, style.accent)
                        .clicked()
                        && !busy
                    {
                        load_more = true;
                    }
                });
            }
            ui.add_space(20.0);
        });
    load_more
}

/// Home tab: header + section chips, then Stream feed, genre Charts, or Spotify & YouTube Importer.
pub fn render_home_tab(ui: &mut Ui, props: HomeViewProps<'_>, action: &mut MainViewAction) {
    let HomeViewProps {
        state,
        signed_in,
        can_stream,
        current_id,
        is_playing,
        compact,
        artwork,
        accent,
        time,
        lang,
    } = props;
    let s = tr(lang);
    let d = dtr(lang);
    let imp = imp_tr(lang);
    let chart_key = (state.chart_kind, state.chart_genre);
    let charts_ready = state.charts_key == Some(chart_key);

    // ── Header: title, refresh, play / shuffle the visible list ─────────────
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(d.home_title)
                .font(bold(22.0))
                .color(text_primary()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if state.home_section != HomeSection::Imported {
                let (rr, rresp) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
                let rresp = rresp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(d.home_refresh_tip);
                ui.painter().circle_filled(
                    rr.center(),
                    15.0,
                    glass(if rresp.hovered() { 0.14 } else { 0.06 }),
                );
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_REFRESH,
                    rr.center(),
                    15.0,
                    text_primary(),
                );
                if rresp.clicked() {
                    match state.home_section {
                        HomeSection::Stream => action.discover.refresh_stream = true,
                        HomeSection::Charts => action.discover.reload_charts = true,
                        HomeSection::Imported => {}
                    }
                }
            }

            let visible: &[Track] = match state.home_section {
                HomeSection::Stream if can_stream => &state.stream,
                HomeSection::Charts if charts_ready => &state.charts,
                _ => &[],
            };
            if !visible.is_empty() {
                if pill_button(ui, s.shuffle_btn, false, accent).clicked() {
                    action.play_shuffled_list = Some(visible.to_vec());
                }
                if pill_button(ui, s.play_btn, true, accent).clicked() {
                    action.play_track_in_list = Some((0, visible.to_vec()));
                }
            }
        });
    });

    ui.add_space(10.0);
    render_smart_radio_hero(ui, state, accent, time, lang, action);
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        for (section, label) in [
            (HomeSection::Stream, d.home_stream_tab),
            (HomeSection::Charts, d.home_charts_tab),
        ] {
            if chip_toggle(ui, label, state.home_section == section, accent).clicked() {
                state.home_section = section;
            }
        }
        let imp_chip_label = if state.imported_playlists.is_empty() {
            imp.home_import_tab.to_string()
        } else {
            format!("{} ({})", imp.home_import_tab, state.imported_playlists.len())
        };
        if chip_toggle(
            ui,
            &imp_chip_label,
            state.home_section == HomeSection::Imported,
            accent,
        )
        .clicked()
        {
            state.home_section = HomeSection::Imported;
        }
    });

    if state.home_section == HomeSection::Charts {
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (kind, label) in [
                (ChartKind::Trending, d.chart_kind_trending),
                (ChartKind::Newest, d.chart_kind_newest),
            ] {
                if chip_toggle(ui, label, state.chart_kind == kind, accent).clicked() {
                    state.chart_kind = kind;
                }
            }
            ui.add_space(12.0);
            for (idx, &(label, _)) in CHART_GENRES.iter().enumerate() {
                let text = if idx == 0 { d.genre_all } else { label };
                if chip_toggle(ui, text, state.chart_genre == idx, accent).clicked() {
                    state.chart_genre = idx;
                }
            }
        });
    }
    ui.add_space(12.0);

    let style = RowStyle {
        current_id,
        is_playing,
        compact,
        accent,
        time,
        lang,
    };

    match state.home_section {
        HomeSection::Stream => {
            if !can_stream {
                let (title, sub) = if signed_in {
                    (d.stream_token_title, d.stream_token_sub)
                } else {
                    (d.stream_signin_title, d.stream_signin_sub)
                };
                empty_state(ui, title, sub);
                ui.add_space(14.0);
                ui.vertical_centered(|ui| {
                    ui.horizontal(|ui| {
                        if signed_in {
                            if pill_button(ui, s.account_settings_btn, true, accent).clicked() {
                                action.open_account_settings = true;
                            }
                        } else if pill_button(ui, s.signin_with_soundcloud, true, accent).clicked()
                        {
                            action.start_browser_oauth = true;
                        }
                        if pill_button(ui, d.browse_trending_btn, false, accent).clicked() {
                            state.home_section = HomeSection::Charts;
                        }
                    });
                });
                return;
            }
            if let Some(err) = state.stream_error.as_deref() {
                error_label(ui, err);
            }
            if track_list(
                ui,
                "home_stream",
                &state.stream,
                state.stream_next.is_some(),
                state.stream_busy,
                (d.stream_empty_title, d.stream_empty_sub),
                &style,
                artwork,
                action,
            ) {
                action.discover.load_more_stream = true;
            }
        }
        HomeSection::Charts => {
            if charts_ready {
                if let Some(err) = state.charts_error.as_deref() {
                    error_label(ui, err);
                }
            }
            let tracks: &[Track] = if charts_ready { &state.charts } else { &[] };
            if track_list(
                ui,
                "home_charts",
                tracks,
                charts_ready && state.charts_next.is_some(),
                state.charts_busy || !charts_ready,
                (d.charts_empty_title, d.charts_empty_sub),
                &style,
                artwork,
                action,
            ) {
                action.discover.load_more_charts = true;
            }
        }
        HomeSection::Imported => {
            render_imported_section(ui, state, artwork, accent, time, lang, action);
        }
    }
}

/// Whether the Search page should render the discover view (Playlists & Albums mode, or an
/// opened / resolved playlist detail) instead of the stock Tracks / Users results.
pub fn search_override_active(state: &DiscoverState, mode: SearchMode) -> bool {
    mode == SearchMode::Playlists || state.open_playlist.is_some()
}

/// Search page discover view: playlist/album detail, or the Playlists & Albums result grid.
pub fn render_search_discover(
    ui: &mut Ui,
    props: SearchDiscoverProps<'_>,
    action: &mut MainViewAction,
) {
    let SearchDiscoverProps {
        state,
        mode,
        source,
        busy,
        error,
        current_id,
        is_playing,
        compact,
        artwork,
        accent,
        time,
        lang,
    } = props;
    let s = tr(lang);
    let d = dtr(lang);
    let imp = imp_tr(lang);

    if let Some(pl) = state.open_playlist.as_ref() {
        let back_lbl = if state.open_playlist_return_home {
            d.nav_home
        } else {
            s.nav_search
        };
        if let Some(platform) = imported_playlist_platform(pl.id) {
            let is_saved = state.imported_playlists.iter().any(|p| p.id == pl.id);
            render_imported_playlist_detail(
                ui,
                back_lbl,
                pl,
                platform,
                is_saved,
                state.open_playlist_busy,
                current_id,
                is_playing,
                compact,
                artwork,
                accent,
                time,
                lang,
                action,
            );
            return;
        }

        let det = render_playlist_detail(
            ui,
            back_lbl,
            pl,
            state.open_playlist_busy,
            current_id,
            is_playing,
            compact,
            artwork,
            accent,
            time,
            lang,
        );
        if det.back {
            action.discover.close_playlist = true;
        }
        if let Some(cid) = det.open_creator {
            action.open_artist = Some(cid);
        }
        if let Some(list) = det.play_all {
            action.play_track_in_list = Some((0, list));
        }
        if let Some(list) = det.play_shuffled {
            action.play_shuffled_list = Some(list);
        }
        if let Some(pair) = det.play_track_at {
            action.play_track_in_list = Some(pair);
        }
        if det.toggle_like.is_some() {
            action.toggle_like = det.toggle_like;
        }
        if det.enqueue_track.is_some() {
            action.enqueue_track = det.enqueue_track;
        }
        if let Some(aid) = det.open_artist {
            action.open_artist = Some(aid);
        }
        return;
    }

    crate::ui::main_view::render_search_header_chips(ui, mode, source, accent, lang, action);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if pill_button(ui, imp.home_import_tab, false, accent).clicked() {
            action.discover.open_home_imports = true;
        }
    });
    ui.add_space(10.0);

    if let Some(err) = error {
        error_label(ui, err);
    }

    let playlists = &state.search_playlists;
    if playlists.is_empty() {
        if busy {
            centered_spinner(ui, time, accent);
        } else {
            empty_state(
                ui,
                d.search_playlists_empty_title,
                d.search_playlists_empty_sub,
            );
        }
        return;
    }

    ui.label(
        egui::RichText::new(format!(
            "{}  ·  {}",
            d.search_playlists_label,
            playlists.len()
        ))
        .font(bold(20.0))
        .color(text_primary()),
    );
    ui.add_space(10.0);

    ScrollArea::vertical()
        .id_salt("motly_search_playlists_grid")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let gap = 14.0;
            let avail = ui.available_width().max(220.0);
            let cols = ((avail + gap) / 186.0).floor().max(1.0) as usize;
            let card_w =
                ((avail - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(150.0);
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
                            action.discover.open_playlist = Some(pl.clone());
                        }
                        if c.play {
                            action.discover.play_playlist = Some(pl.clone());
                        }
                    }
                });
                ui.add_space(10.0);
            }
            if state.search_playlists_has_more {
                ui.add_space(12.0);
                ui.vertical_centered(|ui| {
                    if pill_button(ui, if busy { s.loading } else { s.load_more }, false, accent)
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
