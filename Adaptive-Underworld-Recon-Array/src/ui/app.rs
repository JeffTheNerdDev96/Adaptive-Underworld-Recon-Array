// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Main Desktop Application Shell matching A.U.R.A. v1.0-beta chrome:
// - Top status pill bar (System · Region · Hull · Edition) + Settings / Credits
// - Folder-style connected 10-tab strip with crimson top accent bar
// - Warm Burnt-Iron framed central content pane
// - Bottom Orbitron brand footer with GitHub / Report a bug links
// Zero AI tabs, zero AI buttons, zero LLM status indicators.

use crate::core::config::AppConfig;
use crate::core::events::{AppEvent, EventBus};
use crate::core::version;
use crate::subsystems::combat::CombatService;
use crate::subsystems::intel::IntelService;
use crate::subsystems::map::eve_map;
use crate::subsystems::voip_mumble::VoipService;
use crate::subsystems::xmpp_chat::XmppService;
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
            map_ui.focus_system(&config.current_system);
        }

        Self {
            active_tab: ActiveTab::Intel,
            config,
            bus: EventBus::new(),
            intel,
            combat: CombatService::new(),
            xmpp: XmppService::new(),
            voip: VoipService::new(),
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
        }
    }

    fn poll_subsystems(&mut self) {
        if self.last_poll.elapsed() >= Duration::from_millis(250) {
            self.last_poll = Instant::now();
            let keywords = self.config.effective_channel_keywords();
            if let Some(new_loc) = self
                .intel
                .poll_chatlogs(&self.config.chatlogs_dir(), &keywords)
            {
                self.config.current_system = new_loc.clone();
                self.map_ui.focus_system(&new_loc);
            }
            self.combat.poll_gamelogs(&self.config.gamelogs_dir());
            let _ = self.xmpp.poll();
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
                AppEvent::PilotLocationChanged { system_name, .. } => {
                    self.intel.pilot_system = system_name.clone();
                    self.map_ui.focus_system(&system_name);
                }
                _ => {}
            }
        }
    }

    fn header_telemetry_text(&self) -> String {
        let sys_info = eve_map()
            .lookup_system(&self.intel.pilot_system)
            .map(|(_, s)| format!("{} {:.1} · {}", s.name, s.security, s.region))
            .unwrap_or_else(|| self.intel.pilot_system.clone());
        let hull = if self.fit_ui.fit.hull.is_empty() {
            "Unspecified"
        } else {
            &self.fit_ui.fit.hull
        };
        format!(
            "System: {}  ·  Hull: {}  ·  Standard Edition v{} (Offline-First · No ESI · No AI)",
            sys_info, hull, version::APP_VERSION
        )
    }
}

impl eframe::App for AuraApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_subsystems();

        if self.intel.monitoring_active
            || self.combat.monitoring_active
            || self.xmpp.state != crate::subsystems::xmpp_chat::XmppConnectionState::Disconnected
            || self.voip.state != crate::subsystems::voip_mumble::VoipConnectionState::Disconnected
        {
            ctx.request_repaint_after(Duration::from_millis(250));
        }

        // 1. Top Status Pill Bar (matching v1.0-beta header with crimson bottom rule)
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

        // 2. Bottom Brand Footer Bar (matching v1.0-beta footer with crimson top rule)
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
                // Folder-style connected tab bar (zero AI tab)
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
                                dscan_tab::show(ui, &mut self.dscan_ui);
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
                                utilities_tab::show(ui, &mut self.util_ui, &self.bus);
                            }
                            ActiveTab::Fitting => {
                                fitting_tab::show(ui, &mut self.fit_ui);
                            }
                            ActiveTab::Xmpp => {
                                xmpp_tab::show(ui, &mut self.xmpp_ui, &mut self.xmpp);
                            }
                            ActiveTab::Voip => {
                                voip_tab::show(ui, &mut self.voip_ui, &mut self.voip);
                            }
                        }
                    });
            });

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
                    });
                    ui.horizontal(|ui| {
                        ui.label("Default Alert Hops:");
                        ui.add(egui::DragValue::new(&mut self.config.alert_max_hops).range(1..=15));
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
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(version::APP_FULL_NAME)
                            .family(FontFamily::Name("Orbitron".into()))
                            .color(theme::HUD_AMBER)
                            .strong(),
                    );
                    ui.label(format!(
                        "Standard Edition v{}  |  License: {}",
                        version::APP_VERSION,
                        version::LICENSE_ID
                    ));
                    ui.separator();
                    ui.label("Adaptive Underworld Recon Array is your all-in-one EVE Online tool.");
                    ui.label("This is the standard edition — the base offline-first tactical");
                    ui.label("companion built in Rust with zero ESI calls and no AI enhancements.");
                    ui.add_space(6.0);
                    ui.label("Inspired by RIFT, PYFA, and dscan.info. Map data from Fuzzwork.");
                    ui.label("EVE Online and related marks are trademarks of Fenris Creations / CCP Games.");
                    ui.label("A.U.R.A. is an unofficial, fan-made tool with zero affiliation.");
                });
            if !open {
                self.show_credits_modal = false;
            }
        }
    }
}
