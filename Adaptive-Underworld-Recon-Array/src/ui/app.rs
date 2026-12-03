// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Main Desktop Application Shell:
// - Top status pill bar (System · Region · Hull · Edition) + Settings / Credits
// - Connected 10-tab strip with crimson top accent bar
// - Burnt-iron framed central content pane
// - Bottom Orbitron brand footer with GitHub / issue links

use crate::core::alerts::{is_global_ptt_key_pressed, AlertManager, AlertTone, PTT_KEY_OPTIONS};
use crate::core::config::{AppConfig, ChannelFilterMode};
use crate::core::events::{AppEvent, EventBus};
use crate::core::version;
use crate::subsystems::combat::CombatService;
use crate::subsystems::fleet_comp::evaluate_matchup;
use crate::subsystems::intel::{IntelService, ThreatLevel};
use crate::subsystems::map::eve_map;
use crate::subsystems::voip_mumble::{VoipConnectionState, VoipService};
use crate::subsystems::xmpp_chat::{PingUrgency, XmppService};
use crate::ui::tabs::{
    combat_tab::{self, CombatTabState},
    composition_tab::{self, CompositionTabState},
    dscan_tab::{self, DScanTabState},
    fitting_tab::{self, FittingTabState},
    intel_tab::{self, IntelTabState},
    map_tab::{self, MapTabState},
    utilities_tab::{self, UtilitiesTabState},
    voip_tab::{self, VoipTabState},
    wormhole_tab::{self, WormholeTabState},
    xmpp_tab::{self, XmppTabState},
};
use crate::ui::theme;
use egui::{CornerRadius, FontFamily, RichText, Stroke};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Intel,
    Combat,
    DScan,
    Composition,
    Map,
    Anokis,
    Utilities,
    Fitting,
    Xmpp,
    Voip,
}

pub struct AuraApp {
    active_tab: ActiveTab,
    config: AppConfig,
    bus: EventBus,
    alerts: AlertManager,
    intel: IntelService,
    combat: CombatService,
    xmpp: XmppService,
    voip: VoipService,
    intel_ui: IntelTabState,
    combat_ui: CombatTabState,
    dscan_ui: DScanTabState,
    comp_ui: CompositionTabState,
    map_ui: MapTabState,
    wh_ui: WormholeTabState,
    util_ui: UtilitiesTabState,
    fit_ui: FittingTabState,
    xmpp_ui: XmppTabState,
    voip_ui: VoipTabState,
    show_settings_modal: bool,
    show_credits_modal: bool,
    last_poll: Instant,
    cached_header_sys: String,
    cached_header_hull: String,
    cached_header_text: String,
}

impl AuraApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply_angel_cartel_theme(&cc.egui_ctx);
        let config = AppConfig::load();
        let intel = IntelService::new(
            &config.current_system,
            config.intel_ttl_minutes,
            config.alert_max_hops,
        );
        let mut map_ui = MapTabState::default();
        if !config.current_system.is_empty() {
            map_ui.max_hops = config.map_max_hops;
            map_ui.center_system = config.current_system.clone();
            map_ui.selected_system = config.current_system.clone();
        }

        let mut voip = VoipService::new();
        voip.set_volumes(config.voip_input_gain_pct, config.voip_output_gain_pct);
        voip.set_tx_mode(config.voip_tx_mode, config.voip_vad_threshold);

        Self {
            active_tab: ActiveTab::Intel,
            config,
            bus: EventBus::new(),
            alerts: AlertManager::new(),
            intel,
            combat: CombatService::new(),
            xmpp: XmppService::new(),
            voip,
            intel_ui: IntelTabState::default(),
            combat_ui: CombatTabState::default(),
            dscan_ui: DScanTabState::default(),
            comp_ui: CompositionTabState::default(),
            map_ui,
            wh_ui: WormholeTabState::default(),
            util_ui: UtilitiesTabState::default(),
            fit_ui: FittingTabState::default(),
            xmpp_ui: XmppTabState::default(),
            voip_ui: VoipTabState::default(),
            show_settings_modal: false,
            show_credits_modal: false,
            last_poll: Instant::now(),
            cached_header_sys: String::new(),
            cached_header_hull: String::new(),
            cached_header_text: String::new(),
        }
    }

    fn poll_subsystems(&mut self) {
        self.alerts.prune_expired_toasts();

        // Poll global Push-to-Talk key even when on another tab or while EVE has focus
        if self.voip.state == VoipConnectionState::Connected
            && self.active_tab != ActiveTab::Voip
            && self.config.voip_tx_mode == crate::core::config::VoipTxMode::Ptt
        {
            let held = is_global_ptt_key_pressed(&self.config.voip_ptt_key);
            if held != self.voip.ptt_active {
                self.voip.set_ptt_active(held);
            }
        }

        if self.last_poll.elapsed() >= Duration::from_millis(250) {
            self.last_poll = Instant::now();
            let keywords = self.config.effective_channel_keywords();
            let allow_local_intel = matches!(
                self.config.channel_filter_mode,
                ChannelFilterMode::LocalOnly | ChannelFilterMode::AllChannels
            );
            let (new_loc, new_intel) = self.intel.poll_logs(
                &self.config.chatlogs_dir(),
                &self.config.gamelogs_dir(),
                &keywords,
                allow_local_intel,
                &self.config.monitored_character,
                self.config.max_multibox_clients,
            );
            if let Some(loc) = new_loc {
                self.config.current_system = loc.clone();
                self.map_ui.focus_system(&loc);
                if self.wh_ui.auto_track_local {
                    let next_id = self
                        .wh_ui
                        .chain
                        .track_pilot_jump(&loc, self.wh_ui.selected_node_id);
                    self.wh_ui.selected_node_id = next_id;
                }
            }

            // Trigger Intel audio/desktop alerts respecting alert_min_level & alert_max_hops
            let min_lvl = match self.config.alert_min_level.to_ascii_uppercase().as_str() {
                "LOW" => ThreatLevel::Low,
                "HIGH" => ThreatLevel::High,
                "CRITICAL" => ThreatLevel::Critical,
                _ => ThreatLevel::Elevated,
            };
            for rep in new_intel {
                if rep.is_clear || rep.threat_level < min_lvl {
                    continue;
                }
                if let Some(hops) = rep.hops_from_pilot {
                    if hops <= self.intel.alert_max_hops {
                        let tone = if rep.threat_level >= ThreatLevel::High || rep.has_cyno {
                            AlertTone::IntelCritical
                        } else {
                            AlertTone::IntelWarning
                        };
                        let msg_prefix: String = rep.raw_message.chars().take(80).collect();
                        self.alerts.trigger(
                            &format!("intel:{}|{}", rep.system_name, msg_prefix),
                            format!("[{}] {} ({}j)", rep.threat_level.as_str(), rep.system_name, hops),
                            rep.raw_message.clone(),
                            tone,
                            self.config.alert_debounce_sec,
                            self.config.alert_sound_enabled,
                            self.config.alert_volume_pct,
                            self.config.desktop_alerts_enabled,
                        );
                    }
                }
            }

            self.combat.poll_gamelogs(
                &self.config.gamelogs_dir(),
                &self.config.monitored_character,
                self.config.max_multibox_clients,
            );

            // Trigger XMPP broadcast ping alerts for CTA / StratOp / Formup
            for msg in self.xmpp.poll() {
                if matches!(msg.urgency, PingUrgency::Cta | PingUrgency::StratOp | PingUrgency::Formup) {
                    let tone = if msg.urgency == PingUrgency::Cta {
                        AlertTone::XmppCta
                    } else {
                        AlertTone::XmppStratOp
                    };
                    self.alerts.trigger(
                        &format!("xmpp:{}:{}", msg.room_or_peer, msg.urgency.as_str()),
                        format!("XMPP [{}] — {}", msg.urgency.as_str(), msg.sender),
                        msg.body.clone(),
                        tone,
                        self.config.alert_debounce_sec,
                        self.config.alert_sound_enabled,
                        self.config.alert_volume_pct,
                        self.config.desktop_alerts_enabled,
                    );
                }
            }

            self.voip.poll();
        }

        for ev in self.bus.drain() {
            match ev {
                AppEvent::FocusSystemOnMap { system_name } => {
                    self.map_ui.focus_system(&system_name);
                    self.active_tab = ActiveTab::Map;
                }
                AppEvent::ImportEftToFitting { eft_text } => {
                    self.fit_ui.load_eft(&eft_text);
                    self.active_tab = ActiveTab::Fitting;
                }
                AppEvent::JoinMumbleChannel { channel_path } => {
                    let _ = self.voip.join_channel_by_path(&channel_path);
                    self.active_tab = ActiveTab::Voip;
                }
                AppEvent::SendDScanToHostileComp { raw_text } => {
                    self.comp_ui.hostile_input = raw_text;
                    self.comp_ui.assessment =
                        evaluate_matchup(&self.comp_ui.friendly_input, &self.comp_ui.hostile_input);
                    self.active_tab = ActiveTab::Composition;
                }
                AppEvent::PilotLocationChanged { system_name, .. } => {
                    self.intel.pilot_system = system_name.clone();
                    self.map_ui.focus_system(&system_name);
                }
                _ => {}
            }
        }
    }

    fn header_telemetry_text(&mut self) -> &str {
        let hull = if self.fit_ui.fit.hull.is_empty() {
            "Unspecified"
        } else {
            &self.fit_ui.fit.hull
        };
        if self.cached_header_text.is_empty()
            || self.cached_header_sys != self.intel.pilot_system
            || self.cached_header_hull != hull
        {
            self.cached_header_sys = self.intel.pilot_system.clone();
            self.cached_header_hull = hull.to_string();
            let sys_info = eve_map()
                .lookup_system(&self.intel.pilot_system)
                .map(|(_, s)| format!("{} {:.1} · {}", s.name, s.security, s.region))
                .unwrap_or_else(|| self.intel.pilot_system.clone());
            self.cached_header_text = format!(
                "System: {}  ·  Hull: {}  ·  Standard Edition v{} (Offline-First · No ESI · No AI)",
                sys_info, hull, version::APP_VERSION
            );
        }
        &self.cached_header_text
    }
}

impl eframe::App for AuraApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Clean teardown: disconnect live comms sessions (wiping volatile credentials),
        // stop audio capture/playback streams, and flush persistent settings.
        self.xmpp.disconnect();
        self.voip.disconnect();
        let _ = self.config.save();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let target_scale = self.config.ui_scale.clamp(0.75, 2.0);
        if (ctx.pixels_per_point() - target_scale).abs() > 0.01 {
            ctx.set_pixels_per_point(target_scale);
        }
        self.poll_subsystems();

        if self.intel.monitoring_active
            || self.combat.monitoring_active
            || self.xmpp.state != crate::subsystems::xmpp_chat::XmppConnectionState::Disconnected
            || self.voip.state != crate::subsystems::voip_mumble::VoipConnectionState::Disconnected
        {
            ctx.request_repaint_after(Duration::from_millis(250));
        }

        // 1. Top Status Pill Bar
        egui::TopBottomPanel::top("aura_header_bar")
            .frame(
                egui::Frame::NONE
                    .fill(theme::VOID_GRAY)
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let pill_width = (ui.available_width() - 190.0).max(260.0);
                    egui::Frame::NONE
                        .fill(theme::BURNT_IRON)
                        .stroke(Stroke::new(1.0_f32, theme::BURNT_IRON_BORDER))
                        .inner_margin(egui::Margin::symmetric(14, 6))
                        .corner_radius(CornerRadius::same(14))
                        .show(ui, |ui| {
                            ui.set_min_width(pill_width);
                            ui.label(
                                RichText::new(self.header_telemetry_text())
                                    .color(theme::BONE_IVORY)
                                    .size(12.0),
                            );
                        });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let credits_btn = egui::Button::new(
                            RichText::new("Credits")
                                .family(FontFamily::Name("Orbitron".into()))
                                .size(11.5)
                                .color(theme::BONE_WHITE)
                                .strong(),
                        )
                        .fill(theme::VOID_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT))
                        .min_size(egui::vec2(82.0, 28.0));
                        if ui.add(credits_btn).clicked() {
                            self.show_credits_modal = true;
                        }

                        let settings_btn = egui::Button::new(
                            RichText::new("Settings")
                                .family(FontFamily::Name("Orbitron".into()))
                                .size(11.5)
                                .color(theme::BONE_WHITE)
                                .strong(),
                        )
                        .fill(theme::VOID_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT))
                        .min_size(egui::vec2(86.0, 28.0));
                        if ui.add(settings_btn).clicked() {
                            self.show_settings_modal = true;
                        }
                    });
                });

                // Thin crimson divider line under header
                let rect = ui.max_rect();
                ui.painter().line_segment(
                    [
                        egui::pos2(rect.left() - 12.0, rect.bottom() + 7.0),
                        egui::pos2(rect.right() + 12.0, rect.bottom() + 7.0),
                    ],
                    Stroke::new(1.5_f32, theme::CARTEL_CRIMSON),
                );
            });

        // 2. Bottom Brand Footer Bar
        egui::TopBottomPanel::bottom("aura_footer_bar")
            .frame(
                egui::Frame::NONE
                    .fill(theme::VOID_GRAY)
                    .inner_margin(egui::Margin::symmetric(14, 7)),
            )
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                ui.painter().line_segment(
                    [
                        egui::pos2(rect.left() - 14.0, rect.top() - 7.0),
                        egui::pos2(rect.right() + 14.0, rect.top() - 7.0),
                    ],
                    Stroke::new(1.5_f32, theme::CARTEL_CRIMSON),
                );

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("┃")
                            .color(theme::CARTEL_VERMILION)
                            .size(16.0)
                            .strong(),
                    );
                    ui.label(
                        RichText::new("Adaptive Underworld Recon Array (A.U.R.A.)")
                            .family(FontFamily::Name("Orbitron".into()))
                            .size(13.5)
                            .color(theme::BONE_WHITE)
                            .strong(),
                    );
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("By JeffTheNerdDev96")
                            .color(theme::BONE_MUTED)
                            .size(11.5),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.hyperlink_to(
                            RichText::new("Report a bug")
                                .color(theme::CARTEL_VERMILION)
                                .size(11.5),
                            format!("{}/issues", version::REPO_URL),
                        );
                        ui.add_space(10.0);
                        ui.hyperlink_to(
                            RichText::new("GitHub")
                                .color(theme::CARTEL_VERMILION)
                                .size(11.5),
                            version::REPO_URL,
                        );
                    });
                });
            });

        // 3. Central Area: Folder-Style Connected 10-Tab Strip + Burnt Iron Content Pane
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(theme::VOID_OBSIDIAN)
                    .inner_margin(egui::Margin::symmetric(10, 8)),
            )
            .show(ctx, |ui| {
                // Connected 10-tab bar
                let tabs = [
                    (ActiveTab::Intel, "Live Intel Radar"),
                    (ActiveTab::Combat, "Combat Threat HUD"),
                    (ActiveTab::DScan, "D-Scan"),
                    (ActiveTab::Composition, "Composition"),
                    (ActiveTab::Map, "Map"),
                    (ActiveTab::Anokis, "Anokis"),
                    (ActiveTab::Utilities, "Utilities"),
                    (ActiveTab::Fitting, "Fitting"),
                    (ActiveTab::Xmpp, "XMPP"),
                    (ActiveTab::Voip, "VOIP"),
                ];

                ui.spacing_mut().item_spacing.x = 4.0;
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.horizontal(|ui| {
                    for (tab, label) in tabs {
                        let selected = self.active_tab == tab;
                        let fill = if selected {
                            theme::BURNT_IRON
                        } else {
                            theme::BURNT_IRON_DARK
                        };
                        let stroke = if selected {
                            Stroke::new(1.0_f32, theme::BURNT_IRON_BORDER)
                        } else {
                            Stroke::new(1.0_f32, theme::GRAPHITE)
                        };
                        let text_col = if selected {
                            theme::BONE_WHITE
                        } else {
                            theme::BONE_IVORY
                        };
                        let btn = egui::Button::new(RichText::new(label).color(text_col).size(12.5).strong())
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(CornerRadius {
                                nw: 6,
                                ne: 6,
                                sw: 0,
                                se: 0,
                            })
                            .min_size(egui::vec2(64.0, 32.0));
                        let resp = ui.add(btn);
                        if selected {
                            // Signature crimson top accent strip on active tab
                            let r = resp.rect;
                            ui.painter().line_segment(
                                [egui::pos2(r.left() + 3.0, r.top() + 1.0), egui::pos2(r.right() - 3.0, r.top() + 1.0)],
                                Stroke::new(2.5_f32, theme::CARTEL_VERMILION),
                            );
                        }
                        if resp.clicked() {
                            self.active_tab = tab;
                        }
                    }
                });

                // Warm Burnt-Iron framed main tab content pane
                egui::Frame::NONE
                    .fill(theme::BURNT_IRON)
                    .stroke(Stroke::new(1.0_f32, theme::BURNT_IRON_BORDER))
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(CornerRadius {
                        nw: 0,
                        ne: 6,
                        sw: 6,
                        se: 6,
                    })
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        ui.spacing_mut().item_spacing.y = 6.0;
                        match self.active_tab {
                            ActiveTab::Intel => {
                                intel_tab::show(
                                    ui,
                                    &mut self.intel_ui,
                                    &mut self.intel,
                                    &mut self.config,
                                    &self.bus,
                                );
                            }
                            ActiveTab::Combat => {
                                combat_tab::show(ui, &mut self.combat_ui, &mut self.combat);
                            }
                            ActiveTab::DScan => {
                                dscan_tab::show(ui, &mut self.dscan_ui, &self.bus);
                            }
                            ActiveTab::Composition => {
                                composition_tab::show(ui, &mut self.comp_ui);
                            }
                            ActiveTab::Map => {
                                map_tab::show(ui, &mut self.map_ui, &self.intel, &mut self.config);
                            }
                            ActiveTab::Anokis => {
                                wormhole_tab::show(ui, &mut self.wh_ui);
                            }
                            ActiveTab::Utilities => {
                                utilities_tab::show(ui, &mut self.util_ui, &mut self.combat, &self.bus);
                            }
                            ActiveTab::Fitting => {
                                fitting_tab::show(ui, &mut self.fit_ui);
                            }
                            ActiveTab::Xmpp => {
                                xmpp_tab::show(ui, &mut self.xmpp_ui, &mut self.xmpp, &self.bus);
                            }
                            ActiveTab::Voip => {
                                voip_tab::show(ui, &mut self.voip_ui, &mut self.voip, &mut self.config);
                            }
                        }
                    });
            });

        // In-app tactical toast overlay (top-right)
        if !self.alerts.toasts.is_empty() {
            let mut dismiss_idx: Option<usize> = None;
            egui::Area::new(egui::Id::new("aura_toast_overlay"))
                .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-16.0, 52.0))
                .show(ctx, |ui| {
                    for (idx, toast) in self.alerts.toasts.iter().enumerate() {
                        let border = if toast.is_critical {
                            theme::CARTEL_ALERT
                        } else {
                            theme::HUD_AMBER
                        };
                        egui::Frame::NONE
                            .fill(theme::VOID_PANEL)
                            .stroke(Stroke::new(1.5_f32, border))
                            .inner_margin(egui::Margin::symmetric(12, 8))
                            .corner_radius(CornerRadius::same(6))
                            .show(ui, |ui| {
                                ui.set_max_width(340.0);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&toast.title).color(border).strong().small());
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.small_button("×").clicked() {
                                            dismiss_idx = Some(idx);
                                        }
                                    });
                                });
                                ui.label(RichText::new(&toast.body).color(theme::BONE_WHITE).small());
                            });
                        ui.add_space(4.0);
                    }
                });
            if let Some(idx) = dismiss_idx {
                self.alerts.toasts.remove(idx);
            }
        }

        // Settings Modal
        if self.show_settings_modal {
            let mut open = true;
            let mut close_after_save = false;
            egui::Window::new("A.U.R.A. Settings")
                .open(&mut open)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("EVE Logs Directory:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.config.eve_logs_dir)
                                .desired_width(280.0),
                        );
                        if ui.add(theme::slate_button("Browse...")).clicked() {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                self.config.eve_logs_dir = dir.to_string_lossy().into_owned();
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Intel TTL (minutes):");
                        ui.add(egui::DragValue::new(&mut self.config.intel_ttl_minutes).range(1..=120));
                        ui.label("Alert Hops:");
                        ui.add(egui::DragValue::new(&mut self.config.alert_max_hops).range(1..=15));
                        ui.label("Multibox Clients:");
                        ui.add(egui::DragValue::new(&mut self.config.max_multibox_clients).range(1..=32));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Channel Filter:");
                        egui::ComboBox::from_id_salt("settings_ch_filter")
                            .selected_text(self.config.channel_filter_mode.label())
                            .width(230.0)
                            .show_ui(ui, |ui| {
                                for m in ChannelFilterMode::ALL {
                                    ui.selectable_value(&mut self.config.channel_filter_mode, m, m.label());
                                }
                            });
                        ui.label("Character:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.config.monitored_character)
                                .desired_width(110.0),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("Custom Keywords:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.config.custom_intel_channels)
                                .desired_width(340.0),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("Alert Min Level:");
                        egui::ComboBox::from_id_salt("settings_alert_min")
                            .selected_text(&self.config.alert_min_level)
                            .width(100.0)
                            .show_ui(ui, |ui| {
                                for lvl in ["LOW", "ELEVATED", "HIGH", "CRITICAL"] {
                                    ui.selectable_value(&mut self.config.alert_min_level, lvl.to_string(), lvl);
                                }
                            });
                        ui.label("Debounce (s):");
                        ui.add(egui::DragValue::new(&mut self.config.alert_debounce_sec).range(0..=120));
                        ui.checkbox(&mut self.config.feed_in_range_only, "In-Range Only");
                        ui.checkbox(&mut self.config.feed_hide_system_clears, "Hide CLR");
                    });
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.config.alert_sound_enabled, "Audio Alert Chimes");
                        ui.checkbox(&mut self.config.desktop_alerts_enabled, "Desktop Notifications");
                        ui.label("UI Scale:");
                        ui.add(egui::Slider::new(&mut self.config.ui_scale, 0.75..=1.75).step_by(0.05));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Alert Volume:");
                        ui.add(egui::Slider::new(&mut self.config.alert_volume_pct, 0..=100).suffix("%"));
                        if ui.add(theme::slate_button("Test Chime")).clicked() {
                            crate::core::alerts::play_alert_tone(AlertTone::IntelWarning, self.config.alert_volume_pct);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Global VOIP PTT Key:");
                        egui::ComboBox::from_id_salt("settings_ptt_key")
                            .selected_text(&self.config.voip_ptt_key)
                            .width(160.0)
                            .show_ui(ui, |ui| {
                                for &k in PTT_KEY_OPTIONS {
                                    ui.selectable_value(&mut self.config.voip_ptt_key, k.to_string(), k);
                                }
                            });
                    });
                    ui.add_space(6.0);
                    if ui.add(theme::crimson_button("Save Settings")).clicked() {
                        self.intel.ttl_minutes = self.config.intel_ttl_minutes;
                        self.intel.alert_max_hops = self.config.alert_max_hops;
                        let _ = self.config.save();
                        close_after_save = true;
                    }
                });
            if !open || close_after_save {
                self.show_settings_modal = false;
            }
        }

        // Credits Modal
        if self.show_credits_modal {
            let mut open = true;
            egui::Window::new("About & Credits — A.U.R.A.")
                .open(&mut open)
                .resizable(true)
                .default_size([520.0, 420.0])
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.label(
                            RichText::new(version::APP_FULL_NAME)
                                .family(FontFamily::Name("Orbitron".into()))
                                .color(theme::HUD_AMBER)
                                .strong()
                                .size(16.0),
                        );
                        ui.label(format!(
                            "Standard Edition v{}  |  100% Pure Rust  |  License: {}",
                            version::APP_VERSION,
                            version::LICENSE_ID
                        ));
                        ui.separator();
                        ui.label("Adaptive Underworld Recon Array is an unofficial, offline-first EVE Online tactical companion built in 100% Pure Rust with zero ESI calls, zero cloud telemetry, and zero AI/LLM dependencies.");
                        ui.add_space(8.0);
                        ui.label(RichText::new("Community Inspirations & Data Sources").color(theme::HUD_AMBER).strong());
                        ui.label("• Tactical & Fitting Inspiration: RIFT, PYFA, dscan.info, Tripwire, Pathfinder, Wanderer");
                        ui.label("• Map & Static Data Export (SDE): CCP Games SDE & Fuzzwork Enterprises");
                        ui.label("• Communications Specifications: XMPP Standards Foundation (RFC 6120/6121, XEP-0045/0048/0199/0280) & The Mumble Project (Protobuf + Opus)");
                        ui.label("• Typography: Orbitron Display Font (SIL Open Font License 1.1)");
                        ui.add_space(8.0);
                        ui.label(RichText::new("Rust Ecosystem Crates").color(theme::HUD_AMBER).strong());
                        ui.label("• GUI & Rendering: eframe / egui / egui_extras / image / rfd");
                        ui.label("• Serialization & Data: serde / serde_json / regex / chrono / directories");
                        ui.label("• Concurrency & Networking: crossbeam-channel / native-tls");
                        ui.label("• Audio & Voice: cpal / rusty-opus (pure-Rust Opus VoIP codec)");
                        ui.add_space(8.0);
                        ui.label(RichText::new("Legal & Trademark Notice").color(theme::HUD_AMBER).strong());
                        ui.label("EVE Online, the EVE logo, and all associated logos, designs, artwork, and game mechanics are intellectual property of Fenris Creations / CCP Games. A.U.R.A. is an unofficial, fan-made open-source tool with zero affiliation or endorsement.");
                    });
                });
            if !open {
                self.show_credits_modal = false;
            }
        }
    }
}
