//! Comprehensive `ytm-rs` & `soundcloud_mod`-inspired Settings page:
//! - Audio & EQ (Output device selector, non-DRM 256k HQ toggle, Playback speed, 10-band RBJ Graphic EQ + live response curve + presets + Auto-Headroom)
//! - Appearance (Backdrop style, Brightness, Dynamic/Fixed Accent color, Row density, Frameless titlebar)
//! - Storage & Cache (Live disk usage, LRU ceiling, Clear Audio Cache)
//! - Account & General (Close-to-Tray, OAuth token login, Profile card, Sync Library, Sign Out)
//! - About & Diagnostics (Version, Native Rust architecture, config/crash log paths, MIT attribution)

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Rect, ScrollArea, Sense, Shape,
    Stroke, StrokeKind, Ui,
};

use crate::audio::dsp::MAX_CROSSFADE_SECS;
use crate::audio::eq::{
    custom_preset_match, delete_custom_preset, preset_name, rename_custom_preset, response_db,
    save_custom_preset, BANDS, BAND_LABELS, MAX_DB, MAX_PRESET_NAME_CHARS, PRESETS,
};
use crate::audio::{SleepMode, SleepStatus, SLEEP_PRESETS_MIN};
use crate::config::{AccentMode, AppConfig, BackdropStyle, NetworkProxyMode, ThemeStyle};
use crate::i18n::{
    brightness_label, cache_folder_label, cache_used_label, eq_preset_label, playback_speed_label,
    sleep_preset_min_label, sleep_status_banner, smart_crossfade_label, tr, Language,
};
use crate::models::{LoginBrowserTab, SettingsTab, User};
use crate::ui::icons::{paint_brand_mark, paint_lucide, LUCIDE_REFRESH, LUCIDE_SPEAKER};
use crate::ui::login_view::{render_account_login_card, LoginViewProps};
use crate::ui::theme::{
    bold, glass, regular, semibold, with_alpha, ACCENT, GREEN_GO, text_muted, text_primary,
    text_secondary,
};
use crate::ui::widgets::{chip_toggle, paint_liquid_glass_card, pill_button, toggle_switch};

pub struct SettingsViewProps<'a> {
    pub active_tab: &'a mut SettingsTab,
    pub browser_tab: &'a mut LoginBrowserTab,
    pub show_token: &'a mut bool,
    pub config: &'a mut AppConfig,
    pub output_devices: &'a [String],
    pub cache_bytes: u64,
    pub cache_tracks: usize,
    pub user: Option<&'a User>,
    pub token_input: &'a mut String,
    pub auth_busy: bool,
    pub auth_error: Option<&'a str>,
    pub oauth_waiting_url: Option<&'a str>,
    pub oauth_waiting_host: Option<&'a str>,
    pub has_session_auth: bool,
    pub cfg_path: &'a str,
    pub cache_path: &'a str,
    pub crash_log_path: &'a str,
    pub accent: Color32,
    pub time: f64,
    // [audio]
    pub sleep_status: Option<SleepStatus>,
}

#[derive(Default)]
pub struct SettingsAction {
    pub config_changed: bool,
    pub language_changed: bool,
    pub eq_changed: bool,
    pub speed_changed: Option<f32>,
    pub output_device_changed: Option<Option<String>>,
    pub refresh_devices: bool,
    pub clear_cache: bool,
    pub refresh_cache_stats: bool,
    pub start_browser_oauth: bool,
    pub start_browser_oauth_fallback: bool,
    pub cancel_browser_oauth: bool,
    pub import_browser_cookie: bool,
    pub sign_in_token: Option<String>,
    pub logout: bool,
    pub refresh_library: bool,
    pub open_external_url: Option<String>,
    pub copy_text: Option<String>,
    pub view_my_profile: Option<u64>,
    // [audio]
    pub dsp_changed: bool,
    pub set_sleep_timer: Option<Option<SleepMode>>,
    // [smart-radio]
    pub reset_taste_profile: bool,
}

pub fn render_settings_view(ui: &mut Ui, props: SettingsViewProps<'_>) -> SettingsAction {
    let mut action = SettingsAction::default();
    let lang = props.config.language;
    let s = tr(lang);

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(s.settings_title)
                .font(bold(24.0))
                .color(text_primary()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for option in [Language::Chinese, Language::Vietnamese, Language::English] {
                if chip_toggle(
                    ui,
                    option.native_name(),
                    props.config.language == option,
                    props.accent,
                )
                .clicked()
                    && props.config.language != option
                {
                    props.config.language = option;
                    action.config_changed = true;
                    action.language_changed = true;
                }
            }
        });
    });
    ui.add_space(12.0);

    // ── Section Tabs ─────────────────────────────────────────────────────────
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let tabs = [
            (SettingsTab::Audio, s.tab_audio),
            (SettingsTab::Equalizer, s.tab_equalizer),
            (SettingsTab::Appearance, s.tab_appearance),
            (SettingsTab::Storage, s.tab_storage),
            (SettingsTab::Account, s.tab_account),
            (SettingsTab::Network, "网络代理"),
            (SettingsTab::About, s.tab_about),
        ];
        for (tab, label) in tabs {
            if chip_toggle(ui, label, *props.active_tab == tab, props.accent).clicked() {
                *props.active_tab = tab;
                if tab == SettingsTab::Audio {
                    action.refresh_devices = true;
                } else if tab == SettingsTab::Storage {
                    action.refresh_cache_stats = true;
                }
            }
        }
    });

    ui.add_space(14.0);

    ScrollArea::vertical()
        .id_salt(("motly_settings_scroll", *props.active_tab as u8))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let max_w = ui.available_width().min(780.0);
            ui.set_max_width(max_w);

            match *props.active_tab {
                SettingsTab::Audio => render_audio_tab(
                    ui,
                    &mut action,
                    props.config,
                    props.output_devices,
                    props.sleep_status,
                    props.accent,
                ),
                SettingsTab::Equalizer => {
                    render_equalizer_tab(ui, &mut action, props.config, props.accent)
                }
                SettingsTab::Appearance => {
                    render_appearance_tab(ui, &mut action, props.config, props.accent)
                }
                SettingsTab::Storage => render_storage_tab(
                    ui,
                    &mut action,
                    props.config,
                    props.cache_bytes,
                    props.cache_tracks,
                    props.cache_path,
                    props.accent,
                ),
                SettingsTab::Account => render_account_tab(
                    ui,
                    &mut action,
                    props.config,
                    props.browser_tab,
                    props.show_token,
                    props.user,
                    props.token_input,
                    props.auth_busy,
                    props.auth_error,
                    props.oauth_waiting_url,
                    props.oauth_waiting_host,
                    props.has_session_auth,
                    props.accent,
                    props.time,
                ),
                SettingsTab::Network => render_network_tab(ui, &mut action, props.config, props.accent),
                SettingsTab::About => render_about_tab(
                    ui,
                    props.config.language,
                    props.cfg_path,
                    props.cache_path,
                    props.crash_log_path,
                    props.accent,
                ),
            }
            ui.add_space(28.0);
        });

    action
}

fn section_card(ui: &mut Ui, title: &str, subtitle: &str, add_contents: impl FnOnce(&mut Ui)) {
    let resp = egui::Frame::NONE
        .fill(Color32::TRANSPARENT)
        .inner_margin(egui::Margin::same(18))
        .show(ui, |ui| {
            let panel_rect = ui.max_rect().expand(18.0);
            paint_liquid_glass_card(ui.painter(), panel_rect, 16, 0.20, None);
            ui.set_width(ui.available_width());
            if !title.is_empty() {
                ui.label(
                    egui::RichText::new(title)
                        .font(semibold(15.0))
                        .color(text_primary()),
                );
                if !subtitle.is_empty() {
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new(subtitle)
                            .font(regular(12.5))
                            .color(text_secondary()),
                    );
                }
                ui.add_space(12.0);
            }
            add_contents(ui);
        });
    let _ = resp;
    ui.add_space(14.0);
}

fn render_speed_and_pitch_controls(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    id_prefix: &'static str,
    accent: Color32,
) {
    let lang = config.language;
    let s = tr(lang);

    ui.label(
        egui::RichText::new(playback_speed_label(lang, config.playback_speed))
            .font(semibold(13.5))
            .color(text_primary()),
    );
    ui.add_space(6.0);

    // Quick style & rate chips: Slowed 0.85x (pitch down), Normal 1.0x, Nightcore 1.25x (pitch up), 1.50x, 2.00x
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        let is_slowed = (config.playback_speed - 0.85).abs() < 0.01 && !config.keep_pitch;
        if chip_toggle(ui, s.speed_slowed_chip, is_slowed, accent).clicked() {
            config.playback_speed = 0.85;
            config.keep_pitch = false;
            action.speed_changed = Some(0.85);
            action.dsp_changed = true;
            action.config_changed = true;
        }
        let is_normal = (config.playback_speed - 1.0).abs() < 0.01;
        if chip_toggle(ui, s.speed_normal_chip, is_normal, accent).clicked() {
            config.playback_speed = 1.0;
            action.speed_changed = Some(1.0);
            action.config_changed = true;
        }
        let is_nightcore = (config.playback_speed - 1.25).abs() < 0.01 && !config.keep_pitch;
        if chip_toggle(ui, s.speed_nightcore_chip, is_nightcore, accent).clicked() {
            config.playback_speed = 1.25;
            config.keep_pitch = false;
            action.speed_changed = Some(1.25);
            action.dsp_changed = true;
            action.config_changed = true;
        }
        for &preset in &[0.75f32, 1.5, 2.0] {
            let active = (config.playback_speed - preset).abs() < 0.01;
            if chip_toggle(ui, &format!("{preset:.2}×"), active, accent).clicked() {
                config.playback_speed = preset;
                action.speed_changed = Some(preset);
                action.config_changed = true;
            }
        }
    });

    ui.add_space(8.0);
    let mut spd = config.playback_speed;
    ui.style_mut().spacing.slider_width = (ui.available_width() - 8.0).max(160.0);
    let slider = ui.add(
        egui::Slider::new(&mut spd, 0.5..=2.0)
            .step_by(0.05)
            .show_value(false),
    );
    if slider.changed() {
        config.playback_speed = spd;
        action.speed_changed = Some(spd);
    }
    if slider.drag_stopped() {
        action.config_changed = true;
    }

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                egui::RichText::new(s.keep_pitch_title)
                    .font(semibold(13.5))
                    .color(text_primary()),
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(s.keep_pitch_sub)
                        .font(regular(12.0))
                        .color(text_secondary()),
                )
                .wrap(),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if toggle_switch(ui, (id_prefix, "keep_pitch"), &mut config.keep_pitch, accent) {
                action.dsp_changed = true;
                action.config_changed = true;
            }
        });
    });
}

fn render_audio_tab(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    output_devices: &[String],
    sleep_status: Option<SleepStatus>,
    accent: Color32,
) {
    let lang = config.language;
    let s = tr(lang);

    // ── Output Device ────────────────────────────────────────────────────────
    section_card(
        ui,
        s.audio_device_title,
        s.audio_device_sub,
        |ui| {
            ui.horizontal(|ui| {
                let current_label = config
                    .output_device
                    .as_deref()
                    .unwrap_or(s.system_default);

                egui::ComboBox::from_id_salt("motly_output_device_combo")
                    .width((ui.available_width() - 48.0).clamp(200.0, 420.0))
                    .selected_text(current_label)
                    .show_ui(ui, |ui| {
                        let is_def = config.output_device.is_none();
                        if ui.selectable_label(is_def, s.system_default).clicked() && !is_def {
                            config.output_device = None;
                            action.output_device_changed = Some(None);
                            action.config_changed = true;
                        }
                        for name in output_devices {
                            let selected = config.output_device.as_deref() == Some(name.as_str());
                            if ui.selectable_label(selected, name).clicked() && !selected {
                                config.output_device = Some(name.clone());
                                action.output_device_changed = Some(Some(name.clone()));
                                action.config_changed = true;
                            }
                        }
                    });

                let (r, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                let resp = resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(s.rescan_devices_tip);
                ui.painter().circle_filled(
                    r.center(),
                    15.0,
                    glass(if resp.hovered() { 0.14 } else { 0.07 }),
                );
                paint_lucide(ui.ctx(), ui.painter(), LUCIDE_REFRESH, r.center(), 15.0, text_primary());
                if resp.clicked() {
                    action.refresh_devices = true;
                }
            });

            if output_devices.is_empty() {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                    paint_lucide(ui.ctx(), ui.painter(), LUCIDE_SPEAKER, ir.center(), 14.0, text_muted());
                    ui.label(
                        egui::RichText::new(s.default_endpoint_note)
                            .font(regular(12.0))
                            .color(text_muted()),
                    );
                });
            }
        },
    );

    // ── Streaming Quality, Playback Speed & Pitch ────────────────────────────
    section_card(
        ui,
        s.stream_quality_title,
        s.stream_quality_sub,
        |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(s.prefer_hq_title)
                            .font(semibold(13.5))
                            .color(text_primary()),
                    );
                    ui.label(
                        egui::RichText::new(s.prefer_hq_sub)
                            .font(regular(12.0))
                            .color(text_secondary()),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, "prefer_hq", &mut config.prefer_hq, accent) {
                        action.config_changed = true;
                    }
                });
            });

            ui.add_space(14.0);
            render_speed_and_pitch_controls(ui, action, config, "audio_tab", accent);
        },
    );

    // ── Loudness Normalization, Gapless & Crossfade ──────────────────────────
    section_card(
        ui,
        s.dsp_transitions_title,
        s.dsp_transitions_sub,
        |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(s.normalize_vol_title)
                            .font(semibold(13.5))
                            .color(text_primary()),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(s.normalize_vol_sub)
                                .font(regular(12.0))
                                .color(text_secondary()),
                        )
                        .wrap(),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, "norm_vol", &mut config.normalize_volume, accent) {
                        action.dsp_changed = true;
                        action.config_changed = true;
                    }
                });
            });

            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(s.gapless_title)
                            .font(semibold(13.5))
                            .color(text_primary()),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(s.gapless_sub)
                                .font(regular(12.0))
                                .color(text_secondary()),
                        )
                        .wrap(),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, "gapless_sw", &mut config.gapless, accent) {
                        if !config.gapless {
                            config.crossfade_secs = 0.0;
                        }
                        action.dsp_changed = true;
                        action.config_changed = true;
                    }
                });
            });

            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(s.smart_crossfade_title)
                            .font(semibold(13.5))
                            .color(text_primary()),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(s.smart_crossfade_sub)
                                .font(regular(12.0))
                                .color(text_secondary()),
                        )
                        .wrap(),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, "smart_xf_sw", &mut config.smart_crossfade, accent) {
                        if config.smart_crossfade {
                            config.gapless = true;
                            if config.crossfade_secs < 0.05 {
                                config.crossfade_secs = 5.0;
                            }
                        }
                        action.dsp_changed = true;
                        action.config_changed = true;
                    }
                });
            });

            ui.add_space(14.0);
            ui.label(
                egui::RichText::new(smart_crossfade_label(
                    lang,
                    config.crossfade_secs,
                    config.smart_crossfade,
                ))
                .font(semibold(13.0))
                .color(text_primary()),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                let is_off = config.crossfade_secs < 0.1;
                if chip_toggle(ui, s.xf_chip_off, is_off, accent).clicked() {
                    config.crossfade_secs = 0.0;
                    action.dsp_changed = true;
                    action.config_changed = true;
                }
                let is_3s = (config.crossfade_secs - 3.0).abs() < 0.1;
                if chip_toggle(ui, "3s", is_3s, accent).clicked() {
                    config.crossfade_secs = 3.0;
                    config.gapless = true;
                    action.dsp_changed = true;
                    action.config_changed = true;
                }
                let is_auto_smart =
                    (config.crossfade_secs - 5.0).abs() < 0.1 && config.smart_crossfade;
                if chip_toggle(ui, s.xf_chip_auto_smart, is_auto_smart, accent).clicked() {
                    config.crossfade_secs = 5.0;
                    config.smart_crossfade = true;
                    config.gapless = true;
                    action.dsp_changed = true;
                    action.config_changed = true;
                }
                for &preset_s in &[6.0f32, 8.0] {
                    let sel = (config.crossfade_secs - preset_s).abs() < 0.1;
                    let lbl = format!("{preset_s:.0}s");
                    if chip_toggle(ui, &lbl, sel, accent).clicked() {
                        config.crossfade_secs = preset_s;
                        config.gapless = true;
                        action.dsp_changed = true;
                        action.config_changed = true;
                    }
                }
            });
            ui.add_space(6.0);
            let mut xf = config.crossfade_secs;
            ui.style_mut().spacing.slider_width = (ui.available_width() - 8.0).max(160.0);
            let xf_slider = ui.add(
                egui::Slider::new(&mut xf, 0.0..=MAX_CROSSFADE_SECS)
                    .step_by(0.5)
                    .show_value(false),
            );
            if xf_slider.changed() {
                config.crossfade_secs = xf;
                if xf > 0.0 {
                    config.gapless = true;
                }
                action.dsp_changed = true;
            }
            if xf_slider.drag_stopped() || xf_slider.clicked() {
                action.config_changed = true;
            }
        },
    );

    // ── Sleep Timer ──────────────────────────────────────────────────────────
    section_card(
        ui,
        s.sleep_timer_title,
        s.sleep_timer_sub,
        |ui| {
            if let Some(st) = sleep_status {
                let banner = sleep_status_banner(
                    lang,
                    st.remaining_secs,
                    st.mode == SleepMode::EndOfTrack,
                );
                ui.label(
                    egui::RichText::new(banner)
                        .font(semibold(13.0))
                        .color(GREEN_GO),
                );
                ui.add_space(8.0);
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                for mins in SLEEP_PRESETS_MIN {
                    let active = sleep_status.is_some_and(|st| st.mode == SleepMode::Minutes(mins));
                    let lbl = sleep_preset_min_label(lang, mins);
                    if chip_toggle(ui, &lbl, active, accent).clicked() {
                        action.set_sleep_timer = Some(if active {
                            None
                        } else {
                            Some(SleepMode::Minutes(mins))
                        });
                    }
                }
                let eot_active = sleep_status.is_some_and(|st| st.mode == SleepMode::EndOfTrack);
                if chip_toggle(ui, s.sleep_end_of_track, eot_active, accent).clicked() {
                    action.set_sleep_timer = Some(if eot_active {
                        None
                    } else {
                        Some(SleepMode::EndOfTrack)
                    });
                }
                if sleep_status.is_some()
                    && pill_button(ui, s.sleep_cancel, false, accent).clicked()
                {
                    action.set_sleep_timer = Some(None);
                }
            });
        },
    );

    // ── [native-adblock] Native Ad & Promo Shield ────────────────────────────
    crate::api::adblock::apply_config(config.adblock_enabled, config.hide_preview_tracks);
    section_card(
        ui,
        s.adblock_card_title,
        s.adblock_card_sub,
        |ui| {
            let blocked = crate::api::adblock::blocked_ads_count();
            let badge_text = crate::i18n::adblock_shield_badge(lang, blocked);
            let badge_fg = if config.adblock_enabled {
                GREEN_GO
            } else {
                text_muted()
            };
            let badge_bg = if config.adblock_enabled {
                with_alpha(GREEN_GO, 0.14)
            } else {
                glass(0.06)
            };
            let badge_border = if config.adblock_enabled {
                with_alpha(GREEN_GO, 0.36)
            } else {
                glass(0.14)
            };

            ui.horizontal_wrapped(|ui| {
                egui::Frame::NONE
                    .fill(badge_bg)
                    .stroke(Stroke::new(1.0_f32, badge_border))
                    .corner_radius(CornerRadius::same(99))
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(badge_text)
                                .font(semibold(11.5))
                                .color(badge_fg),
                        );
                    });
            });

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let text_w = (ui.available_width() - 64.0).max(160.0);
                ui.vertical(|ui| {
                    ui.set_max_width(text_w);
                    ui.label(
                        egui::RichText::new(s.adblock_toggle_title)
                            .font(semibold(13.5))
                            .color(text_primary()),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(s.adblock_toggle_sub)
                                .font(regular(12.0))
                                .color(text_secondary()),
                        )
                        .wrap(),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, "native_adblock_sw", &mut config.adblock_enabled, accent) {
                        crate::api::adblock::apply_config(
                            config.adblock_enabled,
                            config.hide_preview_tracks,
                        );
                        action.config_changed = true;
                    }
                });
            });

            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let text_w = (ui.available_width() - 64.0).max(160.0);
                ui.vertical(|ui| {
                    ui.set_max_width(text_w);
                    ui.label(
                        egui::RichText::new(s.hide_previews_title)
                            .font(semibold(13.5))
                            .color(text_primary()),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(s.hide_previews_sub)
                                .font(regular(12.0))
                                .color(text_secondary()),
                        )
                        .wrap(),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(
                        ui,
                        "hide_previews_sw",
                        &mut config.hide_preview_tracks,
                        accent,
                    ) {
                        crate::api::adblock::apply_config(
                            config.adblock_enabled,
                            config.hide_preview_tracks,
                        );
                        action.config_changed = true;
                    }
                });
            });
        },
    );
}

pub const CACHE_LIMIT_MIN_MB: u64 = 50;
pub const CACHE_LIMIT_MAX_MB: u64 = 2000;
pub const CACHE_LIMIT_PRESETS_MB: [u64; 6] = [50, 100, 250, 500, 1000, 2000];

/// Responsive 10-band EQ column width (`>= 24px`) and hit-track width (`14..=26px`)
/// so all 10 bands (`31 Hz`..`16k`) fit narrow settings cards without horizontal overflow.
#[inline]
pub fn eq_band_column_metrics(avail_w: f32) -> (f32, f32) {
    let col_w = (avail_w / 10.0).max(24.0);
    let track_w = (col_w - 10.0).clamp(14.0, 26.0);
    (col_w, track_w)
}

fn render_equalizer_tab(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    accent: Color32,
) {
    let lang = config.language;
    let s = tr(lang);

    // ── 10-Band Graphic Equalizer ────────────────────────────────────────────
    section_card(
        ui,
        s.eq_title,
        s.eq_sub,
        |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(s.eq_enable)
                        .font(semibold(13.5))
                        .color(text_primary()),
                );
                if toggle_switch(ui, "eq_enabled", &mut config.eq_enabled, accent) {
                    action.eq_changed = true;
                    action.config_changed = true;
                }
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new(s.eq_anti_clip)
                        .font(regular(13.0))
                        .color(text_secondary()),
                );
                if toggle_switch(ui, "eq_noclip", &mut config.eq_no_clip, accent) {
                    action.eq_changed = true;
                    action.config_changed = true;
                }
            });

            ui.add_space(12.0);
            // Built-in + Custom Preset chips
            let cur_preset = preset_name(&config.eq_gains);
            let matched_custom = custom_preset_match(&config.eq_custom_presets, &config.eq_gains);
            let new_name_id = Id::new("motly_eq_new_preset_name");
            let rename_idx_id = Id::new("motly_eq_rename_idx");
            let rename_buf_id = Id::new("motly_eq_rename_buf");

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for (name, preset_gains) in PRESETS {
                    let selected = cur_preset == Some(name) && matched_custom.is_none();
                    if chip_toggle(ui, eq_preset_label(lang, name), selected, accent).clicked() {
                        config.eq_gains = preset_gains;
                        if name != "Flat" {
                            config.eq_enabled = true;
                        }
                        ui.ctx().data_mut(|d| d.remove::<usize>(rename_idx_id));
                        action.eq_changed = true;
                        action.config_changed = true;
                    }
                }
                for i in 0..config.eq_custom_presets.len() {
                    let selected = matched_custom == Some(i);
                    let label = config.eq_custom_presets[i].name.clone();
                    if chip_toggle(ui, &label, selected, accent).clicked() {
                        let g = config.eq_custom_presets[i].gains;
                        config.eq_gains = g;
                        if g.iter().any(|v| v.abs() > 0.05) {
                            config.eq_enabled = true;
                        }
                        ui.ctx().data_mut(|d| d.remove::<usize>(rename_idx_id));
                        action.eq_changed = true;
                        action.config_changed = true;
                    }
                }
            });

            // Save / Rename / Delete custom preset bar
            ui.add_space(10.0);
            let renaming_idx = ui
                .ctx()
                .data(|d| d.get_temp::<usize>(rename_idx_id))
                .filter(|&idx| idx < config.eq_custom_presets.len());

            if let Some(r_idx) = renaming_idx {
                let mut rbuf = ui
                    .ctx()
                    .data(|d| d.get_temp::<String>(rename_buf_id))
                    .unwrap_or_else(|| config.eq_custom_presets[r_idx].name.clone());
                ui.horizontal(|ui| {
                    let edit_w = (ui.available_width() - 180.0).clamp(140.0, 260.0);
                    let edit = ui.add_sized(
                        vec2(edit_w, 30.0),
                        egui::TextEdit::singleline(&mut rbuf)
                            .font(regular(13.0))
                            .hint_text(s.eq_custom_placeholder),
                    );
                    if rbuf.chars().count() > MAX_PRESET_NAME_CHARS {
                        rbuf = rbuf.chars().take(MAX_PRESET_NAME_CHARS).collect();
                    }
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let save_clicked = pill_button(ui, s.eq_save_rename_btn, true, accent).clicked();
                    let cancel_clicked = pill_button(ui, s.cancel_btn, false, accent).clicked();

                    if (enter || save_clicked)
                        && rename_custom_preset(&mut config.eq_custom_presets, r_idx, &rbuf)
                    {
                        action.config_changed = true;
                        ui.ctx().data_mut(|d| {
                            d.remove::<usize>(rename_idx_id);
                            d.remove::<String>(rename_buf_id);
                        });
                    } else if cancel_clicked {
                        ui.ctx().data_mut(|d| {
                            d.remove::<usize>(rename_idx_id);
                            d.remove::<String>(rename_buf_id);
                        });
                    } else {
                        ui.ctx().data_mut(|d| d.insert_temp(rename_buf_id, rbuf));
                    }
                });
            } else {
                let mut new_name = ui
                    .ctx()
                    .data(|d| d.get_temp::<String>(new_name_id))
                    .unwrap_or_default();
                ui.horizontal_wrapped(|ui| {
                    let edit_w = 210.0f32.min((ui.available_width() - 130.0).max(120.0));
                    let edit = ui.add_sized(
                        vec2(edit_w, 30.0),
                        egui::TextEdit::singleline(&mut new_name)
                            .font(regular(13.0))
                            .hint_text(s.eq_custom_placeholder),
                    );
                    if new_name.chars().count() > MAX_PRESET_NAME_CHARS {
                        new_name = new_name.chars().take(MAX_PRESET_NAME_CHARS).collect();
                    }
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let save_clicked = pill_button(ui, s.eq_save_preset_btn, false, accent).clicked();
                    if (enter || save_clicked)
                        && save_custom_preset(
                            &mut config.eq_custom_presets,
                            &new_name,
                            &config.eq_gains,
                        )
                        .is_some()
                    {
                        new_name.clear();
                        action.config_changed = true;
                    }
                    ui.ctx().data_mut(|d| d.insert_temp(new_name_id, new_name));

                    if let Some(c_idx) = matched_custom {
                        if pill_button(ui, s.eq_rename_btn, false, accent).clicked() {
                            let cur = config.eq_custom_presets[c_idx].name.clone();
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(rename_idx_id, c_idx);
                                d.insert_temp(rename_buf_id, cur);
                            });
                        }
                        if pill_button(ui, s.eq_delete_btn, false, accent).clicked()
                            && delete_custom_preset(&mut config.eq_custom_presets, c_idx)
                        {
                            action.config_changed = true;
                        }
                    }
                });
            }

            ui.add_space(14.0);
            // Live Frequency Response Curve Canvas
            let graph_w = ui.available_width();
            let (graph_rect, _) = ui.allocate_exact_size(vec2(graph_w, 92.0), Sense::hover());
            let p = ui.painter();
            p.rect_filled(graph_rect, CornerRadius::same(10), Color32::from_rgba_premultiplied(8, 8, 12, 130));
            p.rect_stroke(graph_rect, CornerRadius::same(10), Stroke::new(1.0_f32, glass(0.08)), StrokeKind::Inside);

            // 0 dB center line + +/- 6 dB guides
            for db in [-6.0f32, 0.0, 6.0] {
                let y = graph_rect.center().y - (db / MAX_DB) * (graph_rect.height() * 0.42);
                p.hline(
                    graph_rect.left() + 8.0..=graph_rect.right() - 8.0,
                    y,
                    Stroke::new(1.0_f32, glass(if db == 0.0 { 0.16 } else { 0.06 })),
                );
            }

            let active_gains = if config.eq_enabled {
                config.eq_gains
            } else {
                [0.0; 10]
            };
            let curve_col = if config.eq_enabled {
                accent
            } else {
                text_muted()
            };
            let steps = 72;
            let mut pts = Vec::with_capacity(steps + 1);
            let f_min = 24.0f32;
            let f_max = 18_500.0f32;
            for k in 0..=steps {
                let frac = k as f32 / steps as f32;
                let freq = f_min * (f_max / f_min).powf(frac);
                let db = response_db(&active_gains, freq).clamp(-MAX_DB, MAX_DB);
                let x = egui::lerp((graph_rect.left() + 10.0)..=(graph_rect.right() - 10.0), frac);
                let y = graph_rect.center().y - (db / MAX_DB) * (graph_rect.height() * 0.42);
                pts.push(pos2(x, y));
            }
            p.add(Shape::line(pts, Stroke::new(2.2_f32, curve_col)));

            // Band center dots
            for (i, &hz) in BANDS.iter().enumerate() {
                let frac = (hz / f_min).ln() / (f_max / f_min).ln();
                let x = egui::lerp((graph_rect.left() + 10.0)..=(graph_rect.right() - 10.0), frac);
                let y = graph_rect.center().y
                    - (active_gains[i] / MAX_DB) * (graph_rect.height() * 0.42);
                p.circle_filled(pos2(x, y), 3.5, curve_col);
            }

            ui.add_space(12.0);
            // 10 Interactive Vertical Band Sliders
            let (col_w, track_w) = eq_band_column_metrics(ui.available_width());
            let compact_eq = col_w < 32.0;
            let slider_h = 128.0;
            let (sliders_rect, _) = ui.allocate_exact_size(
                vec2(ui.available_width(), slider_h + 38.0),
                Sense::hover(),
            );

            for i in 0..10 {
                let col_x = sliders_rect.left() + (i as f32 + 0.5) * col_w;
                let track_rect = Rect::from_center_size(
                    pos2(col_x, sliders_rect.top() + 18.0 + slider_h * 0.5),
                    vec2(track_w, slider_h),
                );
                let resp = ui
                    .interact(track_rect, Id::new(("motly_eq_band", i)), Sense::click_and_drag())
                    .on_hover_cursor(CursorIcon::ResizeVertical);

                if resp.double_clicked() {
                    config.eq_gains[i] = 0.0;
                    action.eq_changed = true;
                    action.config_changed = true;
                } else if let Some(ptr) = resp.interact_pointer_pos() {
                    if resp.dragged() || resp.clicked() {
                        let norm = 1.0 - ((ptr.y - track_rect.top()) / slider_h).clamp(0.0, 1.0);
                        let raw_db = (norm * 2.0 - 1.0) * MAX_DB;
                        let snapped = (raw_db * 2.0).round() * 0.5;
                        if (config.eq_gains[i] - snapped).abs() > 0.01 {
                            config.eq_gains[i] = snapped;
                            if !config.eq_enabled {
                                config.eq_enabled = true;
                            }
                            action.eq_changed = true;
                        }
                    }
                }
                if resp.drag_stopped() || resp.clicked() {
                    action.config_changed = true;
                }

                let gain = config.eq_gains[i];
                let rail = Rect::from_center_size(track_rect.center(), vec2(4.0, slider_h));
                ui.painter()
                    .rect_filled(rail, CornerRadius::same(2), glass(0.12));

                let mid_y = track_rect.center().y;
                let knob_y = mid_y - (gain / MAX_DB) * (slider_h * 0.5);
                let active_fill = if config.eq_enabled { accent } else { text_muted() };
                let fill_rect = Rect::from_min_max(
                    pos2(rail.left(), knob_y.min(mid_y)),
                    pos2(rail.right(), knob_y.max(mid_y)),
                );
                ui.painter()
                    .rect_filled(fill_rect, CornerRadius::same(2), active_fill);
                let knob_r = if resp.hovered() || resp.dragged() {
                    if compact_eq { 6.0 } else { 7.0 }
                } else if compact_eq {
                    4.8
                } else {
                    5.5
                };
                ui.painter().circle_filled(
                    pos2(col_x, knob_y),
                    knob_r,
                    if config.eq_enabled { Color32::WHITE } else { text_secondary() },
                );

                // dB readout top, frequency bottom
                ui.painter().text(
                    pos2(col_x, sliders_rect.top() + 6.0),
                    Align2::CENTER_CENTER,
                    if gain > 0.0 {
                        format!("+{gain:.0}")
                    } else {
                        format!("{gain:.0}")
                    },
                    regular(if compact_eq { 9.5 } else { 10.5 }),
                    if gain.abs() > 0.05 && config.eq_enabled {
                        text_primary()
                    } else {
                        text_muted()
                    },
                );
                ui.painter().text(
                    pos2(col_x, sliders_rect.bottom() - 8.0),
                    Align2::CENTER_CENTER,
                    BAND_LABELS[i],
                    semibold(if compact_eq { 9.5 } else { 11.0 }),
                    text_secondary(),
                );
            }
        },
    );

    // Quick Playback Speed & Pitch Lock card right below EQ (accessible from player-bar EQ/Speed button)
    section_card(ui, s.stream_quality_title, "", |ui| {
        render_speed_and_pitch_controls(ui, action, config, "eq_tab", accent);
    });
}

fn render_appearance_tab(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    accent: Color32,
) {
    let lang = config.language;
    let s = tr(lang);

    section_card(ui, s.lang_card_title, s.lang_card_sub, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for option in Language::ALL {
                if chip_toggle(ui, option.native_name(), config.language == option, accent).clicked()
                    && config.language != option
                {
                    config.language = option;
                    action.config_changed = true;
                    action.language_changed = true;
                }
            }
        });
    });

    section_card(ui, "界面主题", "切换整个应用的基础色彩风格，选择后立即预览并自动保存", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for theme in ThemeStyle::ALL {
                let selected = config.theme_style == theme;
                if chip_toggle(ui, theme.label(lang), selected, accent).clicked() && !selected {
                    config.theme_style = theme;
                    crate::ui::theme::apply_theme(ui.ctx(), theme);
                    action.config_changed = true;
                }
            }
        });
    });

    // [opt-07] Low-Spec / Potato PC Mode card
    section_card(ui, s.low_spec_title, "", |ui| {
        ui.horizontal(|ui| {
            let text_w = (ui.available_width() - 64.0).max(160.0);
            ui.vertical(|ui| {
                ui.set_max_width(text_w);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(s.low_spec_sub)
                            .font(regular(12.0))
                            .color(text_secondary()),
                    )
                    .wrap(),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if toggle_switch(ui, "low_spec_mode", &mut config.low_spec, accent) {
                    crate::ui::widgets::set_low_spec_enabled(config.low_spec);
                    action.config_changed = true;
                }
            });
        });
    });

    section_card(
        ui,
        s.backdrop_title,
        s.backdrop_sub,
        |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                for style in BackdropStyle::ALL {
                    if chip_toggle(
                        ui,
                        style.label(lang),
                        config.backdrop_style == style,
                        accent,
                    )
                    .clicked()
                    {
                        config.backdrop_style = style;
                        action.config_changed = true;
                    }
                }
            });

            ui.add_space(14.0);
            ui.label(
                egui::RichText::new(brightness_label(
                    lang,
                    (config.bg_brightness * 100.0).round() as i32,
                ))
                .font(semibold(13.0))
                .color(text_primary()),
            );
            ui.add_space(4.0);
            ui.style_mut().spacing.slider_width = (ui.available_width() - 8.0).max(160.0);
            let slider = ui.add(
                egui::Slider::new(&mut config.bg_brightness, 0.4..=1.6)
                    .step_by(0.05)
                    .show_value(false),
            );
            if slider.drag_stopped() || slider.clicked() {
                action.config_changed = true;
            }
        },
    );

    section_card(
        ui,
        s.accent_title,
        s.accent_sub,
        |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                for mode in AccentMode::ALL {
                    let swatch_col = mode
                        .fixed_rgb()
                        .map(|[r, g, b]| Color32::from_rgb(r, g, b))
                        .unwrap_or(accent);
                    if chip_toggle(
                        ui,
                        mode.label(lang),
                        config.accent_mode == mode,
                        swatch_col,
                    )
                    .clicked()
                    {
                        config.accent_mode = mode;
                        action.config_changed = true;
                    }
                }
            });
        },
    );

    section_card(
        ui,
        s.density_title,
        s.density_sub,
        |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(s.compact_rows_title)
                            .font(semibold(13.5))
                            .color(text_primary()),
                    );
                    ui.label(
                        egui::RichText::new(s.compact_rows_sub)
                            .font(regular(12.0))
                            .color(text_secondary()),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, "compact_rows", &mut config.compact_rows, accent) {
                        action.config_changed = true;
                    }
                });
            });

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(s.frameless_title)
                            .font(semibold(13.5))
                            .color(text_primary()),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(s.frameless_sub)
                                .font(regular(12.0))
                                .color(text_secondary()),
                        )
                        .wrap(),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, "frameless_tb", &mut config.frameless_titlebar, accent) {
                        action.config_changed = true;
                    }
                });
            });
        },
    );
}

fn render_storage_tab(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    cache_bytes: u64,
    cache_tracks: usize,
    cache_path: &str,
    accent: Color32,
) {
    let lang = config.language;
    let s = tr(lang);
    let mb = cache_bytes as f64 / (1024.0 * 1024.0);
    section_card(
        ui,
        s.cache_title,
        s.cache_sub,
        |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(cache_used_label(lang, mb, cache_tracks))
                            .font(semibold(15.0))
                            .color(text_primary()),
                    );
                    ui.label(
                        egui::RichText::new(cache_folder_label(lang, cache_path))
                            .font(regular(12.0))
                            .color(text_muted()),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if pill_button(ui, s.clear_cache_btn, false, accent).clicked() {
                        action.clear_cache = true;
                    }
                });
            });

            ui.add_space(14.0);
            let cur_limit_lbl = match config.audio_cache_limit_mb {
                1000 => "1 GB".to_string(),
                2000 => "2 GB".to_string(),
                mb => format!("{mb} MB"),
            };
            ui.label(
                egui::RichText::new(format!("{} · {cur_limit_lbl}", s.cache_limit_title))
                    .font(semibold(13.0))
                    .color(text_primary()),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                for &limit in &CACHE_LIMIT_PRESETS_MB {
                    let lbl = match limit {
                        1000 => "1 GB".to_string(),
                        2000 => "2 GB".to_string(),
                        _ => format!("{limit} MB"),
                    };
                    if chip_toggle(ui, &lbl, config.audio_cache_limit_mb == limit, accent).clicked()
                    {
                        config.audio_cache_limit_mb = limit;
                        action.config_changed = true;
                    }
                }
            });
            ui.add_space(8.0);
            let mut limit_mb = config
                .audio_cache_limit_mb
                .clamp(CACHE_LIMIT_MIN_MB, CACHE_LIMIT_MAX_MB);
            ui.style_mut().spacing.slider_width = (ui.available_width() - 8.0).max(140.0);
            let limit_slider = ui.add(
                egui::Slider::new(&mut limit_mb, CACHE_LIMIT_MIN_MB..=CACHE_LIMIT_MAX_MB)
                    .step_by(50.0)
                    .show_value(false),
            );
            if limit_slider.changed() {
                config.audio_cache_limit_mb = limit_mb;
            }
            if limit_slider.drag_stopped() || limit_slider.clicked() {
                action.config_changed = true;
            }
        },
    );

    // [library] Pinned offline downloads management card (exempt from LRU cache limit).
    // [opt-07] Cache `offline::snapshot()` + folder path in egui temp data keyed by
    // `offline::revision()` via `Arc` so Storage tab avoids cloning every frame.
    #[derive(Clone)]
    struct CachedOfflineSnapshot {
        revision: u64,
        entries: std::sync::Arc<[crate::library::offline::PinnedEntry]>,
        total_bytes: u64,
        dir_str: std::sync::Arc<str>,
    }

    let ls = crate::library::strings::lib_tr(lang);
    let cur_rev = crate::library::offline::revision();
    let snap_cache_id = Id::new("motly_storage_offline_snap");
    let cached_off = ui
        .ctx()
        .data(|d| d.get_temp::<CachedOfflineSnapshot>(snap_cache_id))
        .filter(|c| c.revision == cur_rev)
        .unwrap_or_else(|| {
            let (count, total_bytes) = crate::library::offline::stats();
            let entries_vec = if count == 0 {
                Vec::new()
            } else {
                crate::library::offline::snapshot().0
            };
            let dir_str = crate::library::offline::dir().display().to_string();
            let fresh = CachedOfflineSnapshot {
                revision: cur_rev,
                entries: entries_vec.into(),
                total_bytes,
                dir_str: dir_str.into(),
            };
            ui.ctx()
                .data_mut(|d| d.insert_temp(snap_cache_id, fresh.clone()));
            fresh
        });
    let off_count = cached_off.entries.len();
    let off_bytes = cached_off.total_bytes;
    let (dl_running, dl_waiting) = crate::library::offline::activity();
    if dl_running {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(if config.low_spec {
                250
            } else {
                200
            }));
    }

    section_card(ui, ls.offline_storage_title, ls.offline_storage_sub, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new(crate::library::strings::offline_stats_label(
                        lang, off_count, off_bytes,
                    ))
                    .font(semibold(15.0))
                    .color(text_primary()),
                );
                ui.label(
                    egui::RichText::new(cache_folder_label(lang, &cached_off.dir_str))
                        .font(regular(12.0))
                        .color(text_muted()),
                );
                if dl_running {
                    ui.label(
                        egui::RichText::new(crate::library::strings::downloading_status(
                            lang, dl_waiting,
                        ))
                        .font(regular(12.0))
                        .color(accent),
                    );
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if (!cached_off.entries.is_empty() || dl_running)
                    && pill_button(ui, ls.remove_all_downloads, false, accent).clicked()
                {
                    crate::library::push_ui_action(crate::library::LibraryUiAction::UnpinAll);
                }
                if pill_button(ui, ls.manage_offline, true, accent).clicked() {
                    crate::library::push_ui_action(crate::library::LibraryUiAction::OpenOffline);
                }
            });
        });

        if !cached_off.entries.is_empty() {
            ui.add_space(12.0);
            const OFF_ROW_H: f32 = 38.0;
            ScrollArea::vertical()
                .id_salt("motly_storage_offline_list")
                .max_height(240.0)
                .show_viewport(ui, |ui, viewport| {
                    let sy = ui.spacing().item_spacing.y;
                    let stride = (OFF_ROW_H + sy).max(1.0);
                    let total = cached_off.entries.len();
                    let first =
                        ((viewport.min.y / stride).floor().max(0.0) as usize).saturating_sub(2);
                    let last = (((viewport.max.y / stride).ceil().max(0.0) as usize) + 2)
                        .min(total);
                    let first = first.min(last);
                    if first > 0 {
                        ui.add_space((first as f32 * stride - sy).max(0.0));
                    }

                    for e in &cached_off.entries[first..last] {
                        let (row_r, _) = ui.allocate_exact_size(
                            vec2(ui.available_width(), OFF_ROW_H),
                            Sense::hover(),
                        );
                        if !ui.is_rect_visible(row_r) {
                            continue;
                        }
                        ui.painter()
                            .rect_filled(row_r, CornerRadius::same(9), glass(0.05));
                        let xr = Rect::from_center_size(
                            pos2(row_r.right() - 20.0, row_r.center().y),
                            vec2(26.0, 26.0),
                        );
                        let xresp = ui
                            .interact(
                                xr,
                                Id::new(("motly_off_rm", e.track.id)),
                                Sense::click(),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand);
                        let xresp = if xresp.hovered() {
                            xresp.on_hover_text(ls.remove_download)
                        } else {
                            xresp
                        };
                        if xresp.hovered() {
                            ui.painter().circle_filled(xr.center(), 12.0, glass(0.12));
                        }
                        paint_lucide(
                            ui.ctx(),
                            ui.painter(),
                            crate::ui::icons::LUCIDE_X,
                            xr.center(),
                            13.5,
                            if xresp.hovered() {
                                text_primary()
                            } else {
                                text_secondary()
                            },
                        );
                        if xresp.clicked() && crate::library::offline::is_pinned(e.track.id) {
                            crate::library::push_ui_action(
                                crate::library::LibraryUiAction::Unpin(e.track.id),
                            );
                        }

                        let q_badge =
                            crate::audio::cache::parse_quality_label(&e.quality).badge();
                        let meta = format!(
                            "{q_badge} · {:.1} MB",
                            e.bytes as f64 / (1024.0 * 1024.0)
                        );
                        let meta_g = ui.painter().layout_no_wrap(
                            meta,
                            regular(11.0),
                            text_muted(),
                        );
                        let meta_x = xr.left() - 8.0 - meta_g.size().x;
                        ui.painter().galley(
                            pos2(meta_x, row_r.center().y - meta_g.size().y * 0.5),
                            meta_g,
                            text_muted(),
                        );

                        let title_w = (meta_x - (row_r.left() + 12.0) - 10.0).max(60.0);
                        let line = format!("{} — {}", e.track.title, e.track.artist);
                        crate::ui::widgets::text_elided(
                            ui,
                            pos2(row_r.left() + 12.0, row_r.center().y - 8.0),
                            &line,
                            regular(12.5),
                            text_primary(),
                            title_w,
                        );
                    }

                    let rest = total.saturating_sub(last);
                    if rest > 0 {
                        ui.add_space((rest as f32 * stride - sy).max(0.0));
                    }
                });
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn render_account_tab(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    browser_tab: &mut LoginBrowserTab,
    show_token: &mut bool,
    user: Option<&User>,
    token_input: &mut String,
    auth_busy: bool,
    auth_error: Option<&str>,
    oauth_waiting_url: Option<&str>,
    oauth_waiting_host: Option<&str>,
    has_session_auth: bool,
    accent: Color32,
    time: f64,
) {
    let lang = config.language;
    let s = tr(lang);

    render_account_login_card(
        ui,
        action,
        LoginViewProps {
            config,
            lang,
            browser_tab,
            show_token,
            user,
            token_input,
            auth_busy,
            auth_error,
            oauth_waiting_url,
            oauth_waiting_host,
            has_session_auth,
            accent,
            time,
        },
    );

    section_card(
        ui,
        s.tray_card_title,
        s.tray_card_sub,
        |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(s.close_to_tray_title)
                            .font(semibold(13.5))
                            .color(text_primary()),
                    );
                    ui.label(
                        egui::RichText::new(s.close_to_tray_sub)
                            .font(regular(12.0))
                            .color(text_secondary()),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, "close_to_tray", &mut config.close_to_tray, accent) {
                        action.config_changed = true;
                    }
                });
            });
        },
    );

    // [desktop-lyrics] Independent, draggable two-line floating lyrics overlay.
    let (lyrics_title, lyrics_sub) = match lang {
        Language::Chinese => ("桌面悬浮歌词", "独立置顶双行歌词；可拖动，右键设置鼠标穿透、歌词颜色和屏幕位置；Ctrl+Alt+L 切换穿透"),
        Language::Vietnamese => ("Lời bài hát nổi", "Lời hai dòng luôn nổi; kéo để di chuyển, nhấp chuột phải để chỉnh xuyên chuột, màu và vị trí"),
        Language::English => ("Floating Desktop Lyrics", "Always-on-top two-line lyrics; drag to move, right-click for click-through, color and position; Ctrl+Alt+L toggles click-through"),
    };
    section_card(ui, lyrics_title, lyrics_sub, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new(lyrics_title)
                        .font(semibold(13.5))
                        .color(text_primary()),
                );
                ui.label(
                    egui::RichText::new(lyrics_sub)
                        .font(regular(12.0))
                        .color(text_secondary()),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if toggle_switch(
                    ui,
                    "desktop_lyrics_enabled",
                    &mut config.desktop_lyrics_enabled,
                    accent,
                ) {
                    action.config_changed = true;
                }
            });
        });
    });

    // [discover] Autoplay Radio (persisted as `config.autoplay_radio`, default ON).
    let d = crate::i18n::dtr(lang);
    section_card(ui, d.autoplay_card_title, d.autoplay_card_sub, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new(d.autoplay_title)
                        .font(semibold(13.5))
                        .color(text_primary()),
                );
                ui.label(
                    egui::RichText::new(d.autoplay_sub)
                        .font(regular(12.0))
                        .color(text_secondary()),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if toggle_switch(ui, "autoplay_radio", &mut config.autoplay_radio, accent) {
                    action.config_changed = true;
                }
            });
        });

        // [smart-radio] Spotify-style Hybrid Taste Ranking toggle + live stats + reset
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let text_w = (ui.available_width() - 64.0).max(160.0);
            ui.vertical(|ui| {
                ui.set_max_width(text_w);
                ui.label(
                    egui::RichText::new(d.smart_radio_title)
                        .font(semibold(13.5))
                        .color(text_primary()),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(d.smart_radio_sub)
                            .font(regular(12.0))
                            .color(text_secondary()),
                    )
                    .wrap(),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if toggle_switch(ui, "smart_radio", &mut config.smart_radio, accent) {
                    action.config_changed = true;
                }
            });
        });

        ui.add_space(10.0);
        let taste_summary = crate::api::smart_radio::global_summary();
        let taste_line =
            crate::api::smart_radio::format_settings_taste_summary(lang, taste_summary);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(taste_line)
                    .font(regular(12.0))
                    .color(text_muted()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if pill_button(ui, d.reset_taste_btn, false, accent).clicked() {
                    action.reset_taste_profile = true;
                }
            });
        });
    });
}


fn render_network_tab(ui: &mut Ui, action: &mut SettingsAction, config: &mut AppConfig, accent: Color32) {
    section_card(ui, "网络代理", "统一配置 SoundCloud 登录、搜索、媒体与重定向请求", |ui| {
        ui.label(egui::RichText::new("代理模式").font(semibold(13.5)).color(text_primary()));
        ui.horizontal_wrapped(|ui| {
            for (mode, label) in [
                (NetworkProxyMode::System, "自动代理"),
                (NetworkProxyMode::Manual, "手动代理"),
                (NetworkProxyMode::Direct, "直连模式"),
            ] {
                if chip_toggle(ui, label, config.network_proxy_mode == mode, accent).clicked()
                    && config.network_proxy_mode != mode {
                    config.network_proxy_mode = mode;
                    action.config_changed = true;
                }
            }
        });
        match config.network_proxy_mode {
            NetworkProxyMode::System => {
                ui.label(egui::RichText::new("使用 Windows / macOS 系统代理及 HTTP_PROXY、HTTPS_PROXY、ALL_PROXY 环境变量。").font(regular(12.0)).color(text_secondary()));
            }
            NetworkProxyMode::Manual => {
                ui.add_space(8.0);
                ui.label("代理地址（HTTP / HTTPS / SOCKS5）");
                if ui.add(egui::TextEdit::singleline(&mut config.network_proxy_url)
                    .hint_text("http://127.0.0.1:7897").desired_width(ui.available_width())).changed() {
                    action.config_changed = true;
                }
            }
            NetworkProxyMode::Direct => {
                ui.label(egui::RichText::new("绕过系统和环境代理，直接连接 SoundCloud。").font(regular(12.0)).color(text_secondary()));
            }
        }
    });
}

fn render_about_tab(
    ui: &mut Ui,
    lang: Language,
    cfg_path: &str,
    cache_path: &str,
    crash_log_path: &str,
    accent: Color32,
) {
    let s = tr(lang);
    section_card(ui, "", "", |ui| {
        ui.horizontal(|ui| {
            let (mr, _) = ui.allocate_exact_size(vec2(48.0, 48.0), Sense::hover());
            ui.painter()
                .rect_filled(mr, CornerRadius::same(12), with_alpha(ACCENT, 0.14));
            paint_brand_mark(ui.painter(), mr.center(), 15.0, accent);
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new(format!("MotlySCL v{}", env!("CARGO_PKG_VERSION")))
                        .font(bold(18.0))
                        .color(text_primary()),
                );
                ui.label(
                    egui::RichText::new(s.about_desc)
                        .font(regular(13.0))
                        .color(text_secondary()),
                );
            });
        });
        ui.add_space(12.0);
        ui.label(
            egui::RichText::new(s.about_engine)
                .font(regular(12.5))
                .color(text_secondary()),
        );
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(format!("{} {cfg_path}", s.about_config_prefix))
                .font(regular(12.0))
                .color(text_muted()),
        );
        ui.label(
            egui::RichText::new(format!("{} {cache_path}", s.about_cache_prefix))
                .font(regular(12.0))
                .color(text_muted()),
        );
        ui.label(
            egui::RichText::new(format!("{}   {crash_log_path}", s.about_crash_prefix))
                .font(regular(12.0))
                .color(text_muted()),
        );
        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(s.about_license)
                .font(regular(12.0))
                .color(text_muted()),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_band_column_metrics_fits_280px_narrow_card_without_overflow() {
        let (col_w_280, track_w_280) = eq_band_column_metrics(280.0);
        assert_eq!(col_w_280, 28.0);
        assert!(10.0 * col_w_280 <= 280.0);
        assert_eq!(track_w_280, 18.0);

        let (col_w_min, track_w_min) = eq_band_column_metrics(200.0);
        assert_eq!(col_w_min, 24.0);
        assert_eq!(track_w_min, 14.0);

        let (col_w_wide, track_w_wide) = eq_band_column_metrics(520.0);
        assert_eq!(col_w_wide, 52.0);
        assert_eq!(track_w_wide, 26.0);
    }

    #[test]
    fn storage_cache_presets_include_50mb_emmc_floor_up_to_2000mb() {
        assert_eq!(CACHE_LIMIT_MIN_MB, 50);
        assert_eq!(CACHE_LIMIT_MAX_MB, 2000);
        assert_eq!(CACHE_LIMIT_PRESETS_MB[0], 50);
        assert!(CACHE_LIMIT_PRESETS_MB.contains(&2000));
    }
}
