//! Library widgets shared by several screens: the track row context menu, the offline pin
//! badge, the playlist detail toolbar, Now Playing "Up Next" header buttons and the modal
//! playlist dialogs (add-to-playlist picker, create, rename, delete).

use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, Id, Pos2, Rect, ScrollArea, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2,
};

use crate::i18n::{tracks_count, Language};
use crate::library::offline::{self, PinState};
use crate::library::strings::lib_tr;
use crate::library::{
    playlist_is_owned, push_ui_action, with_ui_ctx, LibraryDialog, LibraryUiAction,
};
use crate::models::{Playlist, Track};
use crate::ui::icons::{paint_lucide, LUCIDE_CHECK};
use crate::ui::theme::{
    anim_bool, glass, lerp_color, regular, semibold, with_alpha, GREEN_GO, text_muted,
    text_primary, text_secondary,
};
use crate::ui::widgets::{paint_spinner, pill_button, text_elided, toggle_switch};

pub const LUCIDE_DOWNLOAD: &str = "M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M7 10l5 5 5-5M12 15V3";
pub const LUCIDE_ARROW_DOWN: &str = "M12 5v14M19 12l-7 7-7-7";
pub const LUCIDE_LIST_PLUS: &str = "M11 12H3M16 6H3M16 18H3M18 9v6M21 12h-6";
pub const LUCIDE_HISTORY: &str =
    "M3 12a9 9 0 1 0 9-9c-2.52 0-4.93 1-6.74 2.74L3 8M3 3v5h5M12 7v5l4 2";
pub const LUCIDE_PLAY_NEXT: &str =
    "M16 12H3M16 18H3M10 6H3M21 18V8a2 2 0 0 0-2-2h-5M16 8l-2-2 2-2";

/// Small offline indicator drawn on track rows: green check-arrow when pinned, progress ring
/// while downloading, hollow ring while queued. Draws nothing for unpinned tracks.
pub fn paint_pin_badge(ui: &Ui, center: Pos2, track_id: u64, accent: Color32, time: f64, lang: Language) {
    let state = offline::pin_state(track_id);
    let ls = lib_tr(lang);
    let painter = ui.painter();
    let tip = match state {
        PinState::NotPinned => return,
        PinState::Pinned => {
            painter.circle_filled(center, 6.5, with_alpha(GREEN_GO, 0.92));
            paint_lucide(ui.ctx(), painter, LUCIDE_ARROW_DOWN, center, 9.5, Color32::BLACK);
            ls.downloaded_tip
        }
        PinState::Queued => {
            painter.circle_stroke(center, 5.5, Stroke::new(1.4_f32, text_muted()));
            ls.queued_tip
        }
        PinState::Downloading(frac) => {
            painter.circle_stroke(center, 5.5, Stroke::new(1.4_f32, glass(0.18)));
            if frac < 0.0 {
                paint_spinner(painter, center, 5.5, time, accent);
            } else {
                let steps = 24;
                let sweep = std::f32::consts::TAU * frac.clamp(0.02, 1.0);
                let start = -std::f32::consts::FRAC_PI_2;
                let pts: Vec<Pos2> = (0..=steps)
                    .map(|i| {
                        let a = start + sweep * (i as f32 / steps as f32);
                        center + vec2(a.cos() * 5.5, a.sin() * 5.5)
                    })
                    .collect();
                painter.add(Shape::line(pts, Stroke::new(2.0_f32, accent)));
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(120));
            ls.downloading_tip
        }
    };
    let _ = ui
        .interact(
            Rect::from_center_size(center, Vec2::splat(16.0)),
            ui.id().with(("motly_pin_badge", track_id)),
            Sense::hover(),
        )
        .on_hover_text(tip);
}

/// Right-click menu content for any track row. `in_queue` rows (Queue page / Up Next) get
/// queue reordering items keyed by `index`.
pub fn track_context_menu(ui: &mut Ui, track: &Track, index: usize, in_queue: bool, lang: Language) {
    let ls = lib_tr(lang);
    ui.set_min_width(200.0);
    let mut chosen: Option<LibraryUiAction> = None;

    if in_queue {
        if ui.button(ls.play_next).clicked() {
            chosen = Some(LibraryUiAction::QueuePlayNext(index));
        }
        if index > 0 && ui.button(ls.move_up).clicked() {
            chosen = Some(LibraryUiAction::QueueMove {
                from: index,
                to: index - 1,
            });
        }
        if ui.button(ls.move_down).clicked() {
            chosen = Some(LibraryUiAction::QueueMove {
                from: index,
                to: index.saturating_add(1),
            });
        }
        if index > 0 && ui.button(ls.move_to_top).clicked() {
            chosen = Some(LibraryUiAction::QueueMove { from: index, to: 0 });
        }
        if ui.button(ls.move_to_bottom).clicked() {
            chosen = Some(LibraryUiAction::QueueMove {
                from: index,
                to: usize::MAX,
            });
        }
    } else {
        if ui.button(ls.play_next).clicked() {
            chosen = Some(LibraryUiAction::PlayNext(vec![track.clone()]));
        }
        if ui.button(ls.add_to_queue).clicked() {
            chosen = Some(LibraryUiAction::Enqueue(vec![track.clone()]));
        }
    }
    ui.separator();
    if ui.button(ls.add_to_playlist).clicked() {
        chosen = Some(LibraryUiAction::AddToPlaylist(vec![track.clone()]));
    }
    let (row_playlist, history_rows) = with_ui_ctx(|c| (c.row_playlist, c.history_rows));
    if let Some((playlist_id, true)) = row_playlist {
        if ui.button(ls.remove_from_playlist).clicked() {
            chosen = Some(LibraryUiAction::RemoveFromPlaylist {
                playlist_id,
                track_id: track.id,
            });
        }
    }
    if history_rows && ui.button(ls.remove_from_history).clicked() {
        chosen = Some(LibraryUiAction::RemoveFromHistory(track.id));
    }
    ui.separator();
    let pin_label = match offline::pin_state(track.id) {
        PinState::NotPinned => ls.download_offline,
        _ => ls.remove_download,
    };
    if ui.button(pin_label).clicked() {
        chosen = Some(if offline::pin_state(track.id) == PinState::NotPinned {
            LibraryUiAction::Pin(vec![track.clone()])
        } else {
            LibraryUiAction::Unpin(track.id)
        });
    }

    if let Some(action) = chosen {
        push_ui_action(action);
        ui.close();
    }
}

/// Extra buttons in the playlist detail hero: download all, and rename / delete for your
/// own playlists or like / unlike for other people's.
pub fn playlist_toolbar(ui: &mut Ui, pl: &Playlist, accent: Color32, lang: Language) {
    let ls = lib_tr(lang);
    let (signed_in, liked) =
        with_ui_ctx(|c| (c.user_id.is_some(), c.liked_playlists.contains(&pl.id)));
    let has_tracks = pl.track_count > 0 || !pl.tracks.is_empty();
    if has_tracks
        && pill_button(ui, ls.download_btn, false, accent)
            .on_hover_text(ls.download_offline)
            .clicked()
    {
        push_ui_action(LibraryUiAction::PinPlaylist {
            playlist_id: pl.id,
            tracks: pl.tracks.clone(),
            track_count: pl.track_count,
        });
    }
    if !signed_in {
        return;
    }
    if playlist_is_owned(pl) {
        if pill_button(ui, ls.rename, false, accent).clicked() {
            push_ui_action(LibraryUiAction::RenamePlaylist(pl.id));
        }
        if pill_button(ui, ls.delete, false, accent).clicked() {
            push_ui_action(LibraryUiAction::DeletePlaylist(pl.id));
        }
    } else {
        let (label, tip) = if liked {
            (ls.liked_playlist, ls.unlike_playlist_tip)
        } else {
            (ls.like_playlist, ls.like_playlist_tip)
        };
        if pill_button(ui, label, liked, accent).on_hover_text(tip).clicked() {
            let mut summary = pl.clone();
            summary.tracks.clear();
            push_ui_action(LibraryUiAction::SetPlaylistLiked {
                playlist: Box::new(summary),
                liked: !liked,
            });
        }
    }
}

fn icon_button(ui: &mut Ui, icon: &'static str, tip: &str, tint: Option<Color32>) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip);
    let h = anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    if h > 0.01 {
        ui.painter().circle_filled(r.center(), 14.0, glass(0.10 * h));
    }
    let col = tint.unwrap_or_else(|| lerp_color(text_secondary(), Color32::WHITE, h));
    paint_lucide(ui.ctx(), ui.painter(), icon, r.center(), 14.5, col);
    resp.clicked()
}

/// "Add to playlist" + "Download" buttons for the current track in the Up Next header
/// (call inside its right-to-left layout).
pub fn now_playing_header_buttons(ui: &mut Ui, track: Option<&Track>, accent: Color32, lang: Language) {
    let Some(track) = track else {
        return;
    };
    let ls = lib_tr(lang);
    ui.add_space(4.0);
    match offline::pin_state(track.id) {
        PinState::NotPinned => {
            if icon_button(ui, LUCIDE_DOWNLOAD, ls.download_current_tip, None) {
                push_ui_action(LibraryUiAction::Pin(vec![track.clone()]));
            }
        }
        PinState::Pinned => {
            if icon_button(ui, LUCIDE_CHECK, ls.downloaded_tip, Some(GREEN_GO)) {
                push_ui_action(LibraryUiAction::OpenOffline);
            }
        }
        PinState::Queued | PinState::Downloading(_) => {
            let _ = icon_button(ui, LUCIDE_DOWNLOAD, ls.downloading_tip, Some(accent));
        }
    }
    ui.add_space(4.0);
    if icon_button(ui, LUCIDE_LIST_PLUS, ls.add_current_to_playlist_tip, None) {
        push_ui_action(LibraryUiAction::AddToPlaylist(vec![track.clone()]));
    }
}

/// Result of one frame of the library dialog.
pub enum DialogOutcome {
    Idle,
    Close,
    AddTo { playlist_id: u64, tracks: Vec<Track> },
    Create { title: String, private: bool, tracks: Vec<Track> },
    Rename { playlist_id: u64, title: String },
    Delete { playlist_id: u64 },
}

fn dialog_title(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(semibold(16.0)).color(text_primary()));
    ui.add_space(10.0);
}

/// Single-line name field; returns `true` when Enter was pressed inside it.
fn name_field(ui: &mut Ui, text: &mut String, hint: &str) -> bool {
    let resp = ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .char_limit(100)
            .font(regular(13.5))
            .desired_width(f32::INFINITY),
    );
    if ui.memory(|m| m.focused().is_none()) {
        resp.request_focus();
    }
    resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

fn private_row(ui: &mut Ui, private: &mut bool, accent: Color32, label: &str) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        toggle_switch(ui, "motly_lib_private", private, accent);
        ui.add_space(6.0);
        ui.label(egui::RichText::new(label).font(regular(13.0)).color(text_secondary()));
    });
}

fn playlist_pick_row(ui: &mut Ui, pl: &Playlist, accent: Color32, lang: Language) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let h = anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    if h > 0.01 {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(9), with_alpha(accent, 0.16 * h));
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(9),
            Stroke::new(1.0_f32, glass(0.12 * h)),
            StrokeKind::Inside,
        );
    }
    let w = rect.width() - 20.0;
    text_elided(
        ui,
        pos2(rect.left() + 10.0, rect.top() + 4.0),
        &pl.title,
        semibold(13.0),
        text_primary(),
        w,
    );
    text_elided(
        ui,
        pos2(rect.left() + 10.0, rect.top() + 21.0),
        &tracks_count(lang, pl.track_count),
        regular(11.5),
        text_muted(),
        w,
    );
    resp.clicked()
}

/// Clamps modal width (`240..=360px`) and playlist scroll-area height (`96..=260px`)
/// so dialogs never overflow `440–512px` netbook or DPI-scaled viewports.
#[inline]
pub fn compact_modal_metrics(screen_w: f32, screen_h: f32) -> (f32, f32) {
    let modal_w = (screen_w - 36.0).clamp(240.0, 360.0);
    let scroll_max_h = (screen_h - 230.0).clamp(96.0, 260.0);
    (modal_w, scroll_max_h)
}

/// Renders the active library dialog as a modal. `own` lists the user's own playlists.
pub fn render_library_dialog(
    ctx: &egui::Context,
    dialog: &mut LibraryDialog,
    own: &[&Playlist],
    accent: Color32,
    lang: Language,
) -> DialogOutcome {
    if !dialog.is_open() {
        return DialogOutcome::Idle;
    }
    let ls = lib_tr(lang);
    let mut out = DialogOutcome::Idle;
    let screen = ctx.content_rect();
    let (modal_w, scroll_max_h) = compact_modal_metrics(screen.width(), screen.height());
    let compact_v = screen.height() < 500.0;
    let frame = egui::Frame::popup(&ctx.style())
        .inner_margin(egui::Margin::same(if compact_v { 14 } else { 18 }))
        .corner_radius(CornerRadius::same(14));
    let resp = egui::Modal::new(Id::new("motly_library_dialog"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(modal_w);
            match dialog {
                LibraryDialog::Closed => {}
                // Playlist creation is intentionally unavailable in the UI.
                LibraryDialog::CreatePlaylist { .. } => { out = DialogOutcome::Close; }
                LibraryDialog::AddToPlaylist { tracks, .. } => {
                    dialog_title(ui, ls.dialog_add_title);
                    if own.is_empty() {
                        ui.label(
                            egui::RichText::new(ls.no_own_playlists)
                                .font(regular(13.0))
                                .color(text_secondary()),
                        );
                    } else {
                        ScrollArea::vertical()
                            .id_salt("motly_lib_pick_scroll")
                            .max_height(scroll_max_h)
                            .show(ui, |ui| {
                                for pl in own {
                                    if playlist_pick_row(ui, pl, accent, lang) {
                                        out = DialogOutcome::AddTo {
                                            playlist_id: pl.id,
                                            tracks: tracks.clone(),
                                        };
                                    }
                                }
                            });
                    }
                    ui.add_space(12.0);
                    if pill_button(ui, ls.cancel_btn, false, accent).clicked() {
                        out = DialogOutcome::Close;
                    }
                }
                LibraryDialog::RenamePlaylist { playlist_id, title } => {
                    dialog_title(ui, ls.dialog_rename_title);
                    let enter = name_field(ui, title, ls.playlist_name_hint);
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        let save = pill_button(ui, ls.save_btn, true, accent).clicked();
                        if (save || enter) && !title.trim().is_empty() {
                            out = DialogOutcome::Rename {
                                playlist_id: *playlist_id,
                                title: title.trim().to_string(),
                            };
                        }
                        if pill_button(ui, ls.cancel_btn, false, accent).clicked() {
                            out = DialogOutcome::Close;
                        }
                    });
                }
                LibraryDialog::ConfirmDelete { playlist_id, title } => {
                    dialog_title(ui, ls.dialog_delete_title);
                    ui.label(egui::RichText::new(title.as_str()).font(semibold(13.5)).color(text_primary()));
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(ls.dialog_delete_body)
                                .font(regular(12.5))
                                .color(text_secondary()),
                        )
                        .wrap(),
                    );
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if pill_button(ui, ls.delete, true, accent).clicked() {
                            out = DialogOutcome::Delete {
                                playlist_id: *playlist_id,
                            };
                        }
                        if pill_button(ui, ls.cancel_btn, false, accent).clicked() {
                            out = DialogOutcome::Close;
                        }
                    });
                }
            }
        });
    if matches!(out, DialogOutcome::Idle) && resp.should_close() {
        out = DialogOutcome::Close;
    }
    out
}

/// Right-click context menu for playlist cards and sidebar playlist items.
pub fn playlist_context_menu(ui: &mut Ui, pl: &Playlist, lang: Language) {
    let ls = lib_tr(lang);
    ui.set_min_width(190.0);
    let (signed_in, liked) =
        with_ui_ctx(|c| (c.user_id.is_some(), c.liked_playlists.contains(&pl.id)));
    let mut chosen: Option<LibraryUiAction> = None;

    if (pl.track_count > 0 || !pl.tracks.is_empty()) && ui.button(ls.download_offline).clicked() {
        chosen = Some(LibraryUiAction::PinPlaylist {
            playlist_id: pl.id,
            tracks: pl.tracks.clone(),
            track_count: pl.track_count,
        });
    }

    if signed_in {
        if pl.track_count > 0 || !pl.tracks.is_empty() {
            ui.separator();
        }
        if playlist_is_owned(pl) {
            if ui.button(ls.rename).clicked() {
                chosen = Some(LibraryUiAction::RenamePlaylist(pl.id));
            }
            if ui.button(ls.delete).clicked() {
                chosen = Some(LibraryUiAction::DeletePlaylist(pl.id));
            }
        } else {
            let label = if liked {
                ls.unlike_playlist_tip
            } else {
                ls.like_playlist_tip
            };
            if ui.button(label).clicked() {
                let mut summary = pl.clone();
                summary.tracks.clear();
                chosen = Some(LibraryUiAction::SetPlaylistLiked {
                    playlist: Box::new(summary),
                    liked: !liked,
                });
            }
        }
    }

    if let Some(action) = chosen {
        push_ui_action(action);
        ui.close();
    }
}

#[derive(Default)]
pub struct QueueListAction {
    pub play_index: Option<usize>,
    pub toggle_like: Option<(u64, bool)>,
    pub remove_index: Option<usize>,
    pub open_artist: Option<u64>,
}

/// Virtualized queue list with pointer drag-and-drop reordering, edge auto-scroll,
/// insertion indicator and right-click context actions.
#[allow(clippy::too_many_arguments)]
pub fn render_reorderable_queue_list(
    ui: &mut Ui,
    scroll_id: &'static str,
    queue: &[Track],
    queue_index: Option<usize>,
    is_playing: bool,
    compact: bool,
    artwork: &mut crate::artwork::ArtworkCache,
    accent: Color32,
    time: f64,
    lang: Language,
) -> QueueListAction {
    let mut out = QueueListAction::default();
    let dnd_id = Id::new((scroll_id, "dnd_from"));

    ScrollArea::vertical()
        .id_salt(scroll_id)
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let mut drag_from = ui.ctx().data(|d| d.get_temp::<usize>(dnd_id));
            if drag_from.is_some_and(|f| f >= queue.len())
                || ui.input(|i| i.key_pressed(egui::Key::Escape))
            {
                drag_from = None;
                ui.ctx().data_mut(|d| d.remove::<usize>(dnd_id));
            }

            let rows = crate::ui::widgets::virtual_rows_begin(ui, viewport, queue.len(), compact);
            let mut row_rects: Vec<(usize, Rect)> = Vec::with_capacity(rows.len());

            for (i, item) in queue.iter().enumerate().skip(rows.start).take(rows.len()) {
                let r = crate::ui::widgets::track_row(
                    ui,
                    (scroll_id, i, item.id),
                    i,
                    item,
                    queue_index == Some(i),
                    is_playing,
                    true,
                    compact,
                    artwork,
                    accent,
                    time,
                    lang,
                );
                if let Some(rect) = r.row_rect {
                    if drag_from == Some(i) {
                        ui.painter().rect_stroke(
                            rect,
                            CornerRadius::same(11),
                            Stroke::new(1.5_f32, with_alpha(accent, 0.72)),
                            StrokeKind::Inside,
                        );
                    }
                    row_rects.push((i, rect));
                }
                if r.dragging && drag_from.is_none() {
                    drag_from = Some(i);
                    ui.ctx().data_mut(|d| d.insert_temp(dnd_id, i));
                }
                if drag_from.is_none() {
                    if r.play {
                        out.play_index = Some(i);
                    }
                    if r.toggle_like {
                        out.toggle_like = Some((item.id, !item.liked));
                    }
                    if r.remove {
                        out.remove_index = Some(i);
                    }
                    if let Some(aid) = r.open_artist {
                        out.open_artist = Some(aid);
                    }
                }
            }

            crate::ui::widgets::virtual_rows_end(ui, queue.len(), &rows, compact);
            ui.add_space(16.0);

            let Some(from) = drag_from else {
                return;
            };
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);

            let ptr = ui
                .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.latest_pos()));
            let clip = ui.clip_rect();
            if let Some(p) = ptr {
                let edge = 36.0;
                if p.y < clip.top() + edge {
                    ui.scroll_with_delta(vec2(0.0, 6.0));
                    ui.ctx().request_repaint();
                } else if p.y > clip.bottom() - edge {
                    ui.scroll_with_delta(vec2(0.0, -6.0));
                    ui.ctx().request_repaint();
                }
            }

            let slot = match (ptr, row_rects.first(), row_rects.last()) {
                (Some(p), Some(&(first_i, first_r)), Some(&(last_i, _))) => {
                    if let Some(&(idx, _)) = row_rects.iter().find(|(_, r)| p.y < r.center().y) {
                        idx
                    } else if p.y < first_r.top() {
                        first_i
                    } else {
                        last_i + 1
                    }
                }
                _ => from,
            };

            if crate::library::queue_ops::slot_to_target(from, slot, queue.len()).is_some() {
                let gap_half = ui.spacing().item_spacing.y * 0.5;
                let line_bounds = row_rects
                    .iter()
                    .find(|(idx, _)| *idx == slot)
                    .map(|(_, r)| (r.left(), r.right(), r.top() - gap_half))
                    .or_else(|| {
                        slot.checked_sub(1).and_then(|prev| {
                            row_rects
                                .iter()
                                .find(|(idx, _)| *idx == prev)
                                .map(|(_, r)| (r.left(), r.right(), r.bottom() + gap_half))
                        })
                    });
                if let Some((lx, rx, ly)) = line_bounds {
                    ui.painter().line_segment(
                        [pos2(lx + 8.0, ly), pos2(rx - 8.0, ly)],
                        Stroke::new(2.4_f32, accent),
                    );
                    ui.painter().circle_filled(pos2(lx + 8.0, ly), 4.0, accent);
                }
            }

            if let Some(p) = ptr {
                let over = ui.ctx().layer_painter(egui::LayerId::new(
                    egui::Order::Tooltip,
                    Id::new((scroll_id, "dnd_ghost")),
                ));
                let title: String = queue[from].title.chars().take(42).collect();
                let galley = over.layout_no_wrap(title, semibold(12.0), Color32::WHITE);
                let g_rect = Rect::from_min_size(p + vec2(14.0, -14.0), galley.size() + vec2(18.0, 10.0));
                over.rect_filled(
                    g_rect,
                    CornerRadius::same(8),
                    Color32::from_rgba_unmultiplied(18, 20, 28, 232),
                );
                over.rect_stroke(
                    g_rect,
                    CornerRadius::same(8),
                    Stroke::new(1.0_f32, with_alpha(accent, 0.75)),
                    StrokeKind::Inside,
                );
                over.galley(g_rect.min + vec2(9.0, 5.0), galley, Color32::WHITE);
            }

            if !ui.input(|i| i.pointer.primary_down()) {
                ui.ctx().data_mut(|d| d.remove::<usize>(dnd_id));
                if let Some(to) = crate::library::queue_ops::slot_to_target(from, slot, queue.len())
                {
                    push_ui_action(LibraryUiAction::QueueMove { from, to });
                }
            }
        });

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_modal_metrics_fit_440px_and_512px_screens_without_overflow() {
        let (w_640, h_440) = compact_modal_metrics(640.0, 440.0);
        assert_eq!(w_640, 360.0);
        assert_eq!(h_440, 210.0);
        assert!(h_440 + 214.0 <= 440.0);

        let (w_narrow, h_tiny) = compact_modal_metrics(300.0, 310.0);
        assert_eq!(w_narrow, 264.0);
        assert_eq!(h_tiny, 96.0);

        let (w_min, _) = compact_modal_metrics(250.0, 440.0);
        assert_eq!(w_min, 240.0);

        let (w_wide, h_tall) = compact_modal_metrics(1280.0, 760.0);
        assert_eq!(w_wide, 360.0);
        assert_eq!(h_tall, 260.0);
    }
}
