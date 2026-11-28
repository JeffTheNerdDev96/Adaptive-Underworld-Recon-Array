// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Rust Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Main Desktop Application Shell hosting all 10 non-AI tactical tabs.

use crate::core::config::AppConfig;
use crate::core::events::{AppEvent, EventBus};
use crate::core::version;
use crate::subsystems::combat::CombatService;
use crate::subsystems::intel::IntelService;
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
use egui::{FontFamily, RichText};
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
    status_line: String,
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
            status_line: format!("{} {} ready — 100% Offline-First, Zero ESI, Zero AI.", version::APP_NAME, version::APP_VERSION),
            last_poll: Instant::now(),
        }
    }

    fn poll_subsystems(&mut self) {
        if self.last_poll.elapsed() >= Duration::from_millis(250) {
            self.last_poll = Instant::now();
            if let Some(new_loc) = self
                .intel
                .poll_chatlogs(&self.config.chatlogs_dir(), &self.config.intel_channels)
            {
                self.config.current_system = new_loc.clone();
                self.map_ui.focus_system(&new_loc);
                self.status_line = format!("Pilot location updated: {}", new_loc);
            }
            self.combat.poll_gamelogs(&self.config.gamelogs_dir());
            let new_xmpp = self.xmpp.poll();
            if let Some(last) = new_xmpp.first() {
                self.status_line = format!(
                    "XMPP [{}] {}: {}",
                    last.urgency.as_str(),
                    last.sender,
                    last.body
                );
            }
            self.voip.poll();
        }

        // Drain decoupled cross-tab events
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
                AppEvent::StatusMessage(msg) => {
                    self.status_line = msg;
                }
                _ => {}
            }
        }
    }
}

impl eframe::App for AuraApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_subsystems();

        // Keep live tailers / comms responsive
        if self.intel.monitoring_active
            || self.combat.monitoring_active
            || self.xmpp.state != crate::subsystems::xmpp_chat::XmppConnectionState::Disconnected
            || self.voip.state != crate::subsystems::voip_mumble::VoipConnectionState::Disconnected
        {
            ctx.request_repaint_after(Duration::from_millis(250));
        }

        // Top Brand Chrome + 10 Canonical Tabs (Zero AI Tab)
        egui::TopBottomPanel::top("aura_top_bar")
            .frame(
                egui::Frame::NONE
                    .fill(theme::VOID_GRAY)
                    .stroke(egui::Stroke::new(1.0_f32, theme::GRAPHITE))
                    .inner_margin(egui::Margin::symmetric(10, 6)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("A.U.R.A.")
                            .family(FontFamily::Name("Orbitron".into()))
                            .size(18.0)
                            .color(theme::CARTEL_VERMILION)
                            .strong(),
                    );
                    ui.label(
                        RichText::new(format!("MAIN EDITION v{}", version::APP_VERSION))
                            .color(theme::BONE_MUTED)
                            .small(),
                    );
                    ui.separator();
                    ui.label(
                        RichText::new(format!("LOC: {}", self.intel.pilot_system))
                            .color(theme::HUD_AMBER)
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Credits").clicked() {
                            self.show_credits_modal = true;
                        }
                        if ui.button("⚙ Settings").clicked() {
                            self.show_settings_modal = true;
                        }
                    });
                });

                ui.add_space(4.0);

                ui.horizontal_wrapped(|ui| {
                    let tabs = [
                        (ActiveTab::Intel, "Live Intel Radar"),
                        (ActiveTab::Combat, "Combat & Threat HUD"),
                        (ActiveTab::DScan, "D-Scan"),
                        (ActiveTab::Composition, "Composition"),
                        (ActiveTab::Map, "Map"),
                        (ActiveTab::Anokis, "Anokis"),
                        (ActiveTab::Utilities, "Utilities"),
                        (ActiveTab::Fitting, "Fitting"),
                        (ActiveTab::Xmpp, "XMPP"),
                        (ActiveTab::Voip, "VOIP"),
                    ];
                    for (tab, label) in tabs {
                        let selected = self.active_tab == tab;
                        let btn = egui::Button::new(
                            RichText::new(label).color(if selected {
                                theme::BONE_WHITE
                            } else {
                                theme::BONE_IVORY
                            }),
                        )
                        .fill(if selected {
                            theme::CARTEL_CRIMSON
                        } else {
                            theme::BURNT_IRON
                        });
                        if ui.add(btn).clicked() {
                            self.active_tab = tab;
                        }
                    }
                });
            });

        // Bottom Status Bar
        egui::TopBottomPanel::bottom("aura_status_bar")
            .frame(
                egui::Frame::NONE
                    .fill(theme::VOID_GRAY)
                    .stroke(egui::Stroke::new(1.0_f32, theme::GRAPHITE))
                    .inner_margin(egui::Margin::symmetric(10, 4)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&self.status_line).color(theme::BONE_MUTED).small());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new("NO ESI • NO AI • OFFLINE-FIRST")
                                .color(theme::STATUS_ONLINE)
                                .small(),
                        );
                    });
                });
            });

        // Main Tab Viewport
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(theme::VOID_OBSIDIAN)
                    .inner_margin(egui::Margin::same(10)),
            )
            .show(ctx, |ui| match self.active_tab {
                ActiveTab::Intel => {
                    intel_tab::show(ui, &mut self.intel_ui, &mut self.intel, &mut self.config, &self.bus);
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
            });

        // Settings Modal
        if self.show_settings_modal {
            let mut open = true;
            egui::Window::new("A.U.R.A. Settings")
                .open(&mut open)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("EVE Logs Directory:");
                        ui.add(egui::TextEdit::singleline(&mut self.config.eve_logs_dir).desired_width(280.0));
                        if ui.button("Browse...").clicked() {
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
                    if ui.button("Save Settings").clicked() {
                        self.intel.ttl_minutes = self.config.intel_ttl_minutes;
                        self.intel.alert_max_hops = self.config.alert_max_hops;
                        match self.config.save() {
                            Ok(()) => self.status_line = "Settings saved locally.".to_string(),
                            Err(e) => self.status_line = format!("Failed to save settings: {}", e),
                        }
                    }
                });
            if !open {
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
                    ui.label(RichText::new(version::APP_FULL_NAME).color(theme::HUD_AMBER).strong());
                    ui.label(format!("Version: {}  |  License: {}", version::APP_VERSION, version::LICENSE_ID));
                    ui.separator();
                    ui.label("Adaptive Underworld Recon Array is your all-in-one EVE Online tool.");
                    ui.label("This is the main edition: an offline-first tactical companion");
                    ui.label("built in Rust with zero ESI calls and no AI or local models.");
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
