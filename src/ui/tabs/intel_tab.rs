// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Rust Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 1: Live Intel Radar

use crate::core::config::AppConfig;
use crate::core::events::{AppEvent, EventBus};
use crate::subsystems::intel::{parse_intel_line, IntelService, ThreatLevel};
use crate::ui::theme;
use egui::{Color32, RichText, ScrollArea};

pub struct IntelTabState {
    pub manual_input: String,
    pub filter_text: String,
    pub only_within_alert_hops: bool,
}

impl Default for IntelTabState {
    fn default() -> Self {
        Self {
            manual_input: String::new(),
            filter_text: String::new(),
            only_within_alert_hops: false,
        }
    }
}

fn threat_color(t: ThreatLevel) -> Color32 {
    match t {
        ThreatLevel::Clear => theme::STATUS_ONLINE,
        ThreatLevel::Low => theme::HUD_CYAN,
        ThreatLevel::Elevated => theme::HUD_AMBER,
        ThreatLevel::High => Color32::from_rgb(0xEA, 0x58, 0x0C),
        ThreatLevel::Critical => theme::CARTEL_ALERT,
    }
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut IntelTabState,
    intel: &mut IntelService,
    config: &mut AppConfig,
    bus: &EventBus,
) {
    ui.horizontal(|ui| {
        theme::section_heading(ui, "LIVE INTEL RADAR");
        ui.separator();
        let toggle_lbl = if intel.monitoring_active {
            "⏹ Stop Log Tailing"
        } else {
            "▶ Start Log Tailing"
        };
        if ui.button(toggle_lbl).clicked() {
            intel.monitoring_active = !intel.monitoring_active;
        }
        ui.separator();
        ui.label("Pilot System:");
        let resp = ui.add(
            egui::TextEdit::singleline(&mut intel.pilot_system)
                .desired_width(120.0)
                .hint_text("e.g. Jita"),
        );
        if resp.changed() {
            config.current_system = intel.pilot_system.clone();
            intel.recompute_hops();
        }
        ui.label("Alert Hops:");
        if ui
            .add(egui::DragValue::new(&mut intel.alert_max_hops).range(1..=15))
            .changed()
        {
            config.alert_max_hops = intel.alert_max_hops;
        }
        ui.checkbox(&mut state.only_within_alert_hops, "Within Alert Range");
        if ui.button("Clear Feed").clicked() {
            intel.reports.clear();
            intel.active_threats.clear();
            intel.last_alert_banner = None;
        }
    });

    if let Some(ref banner) = intel.last_alert_banner {
        egui::Frame::NONE
            .fill(theme::CARTEL_CRIMSON_DIM)
            .stroke(egui::Stroke::new(1.0_f32, theme::CARTEL_ALERT))
            .inner_margin(6.0)
            .corner_radius(4.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("⚠ PROXIMITY ALERT:").color(theme::HUD_AMBER).strong());
                    ui.label(RichText::new(banner).color(theme::BONE_WHITE).strong());
                });
            });
    }

    ui.add_space(4.0);

    // Manual / Paste Intel Test Bar
    ui.horizontal(|ui| {
        ui.label("Paste / Test Intel Line:");
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.manual_input)
                .desired_width(420.0)
                .hint_text("e.g. [ 2026.11.28 12:00:00 ] Scout > Old Man Star +5 Sabre Locus cyno"),
        );
        if (ui.button("Ingest").clicked()
            || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))))
            && !state.manual_input.trim().is_empty()
        {
            if let Some(rep) = parse_intel_line(&state.manual_input, "Manual", &intel.pilot_system) {
                intel.ingest_report(rep);
                state.manual_input.clear();
            }
        }
        ui.separator();
        ui.label("Filter:");
        ui.add(
            egui::TextEdit::singleline(&mut state.filter_text)
                .desired_width(140.0)
                .hint_text("system / ship / pilot"),
        );
    });

    ui.separator();

    // Split: Active Threat Radar (left) & Live Feed Stream (right)
    ui.columns(2, |cols| {
        cols[0].label(
            RichText::new(format!(
                "Active Threats ({} systems, {}m TTL)",
                intel.active_threats.len(),
                intel.ttl_minutes
            ))
            .color(theme::HUD_AMBER)
            .strong(),
        );
        ScrollArea::vertical()
            .id_salt("intel_active_threats")
            .max_height(cols[0].available_height() - 10.0)
            .show(&mut cols[0], |ui| {
                let mut threats: Vec<_> = intel.active_threats.values().cloned().collect();
                threats.sort_by(|a, b| {
                    b.threat_level
                        .cmp(&a.threat_level)
                        .then_with(|| a.hops_from_pilot.cmp(&b.hops_from_pilot))
                });
                for rep in threats {
                    if state.only_within_alert_hops
                        && rep.hops_from_pilot.is_none_or(|h| h > intel.alert_max_hops)
                    {
                        continue;
                    }
                    egui::Frame::NONE
                        .fill(theme::VOID_PANEL)
                        .stroke(egui::Stroke::new(1.0_f32, threat_color(rep.threat_level)))
                        .inner_margin(6.0)
                        .corner_radius(4.0)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("[{}]", rep.threat_level.as_str()))
                                        .color(threat_color(rep.threat_level))
                                        .strong(),
                                );
                                if ui.link(RichText::new(&rep.system_name).strong()).clicked() {
                                    bus.publish(AppEvent::FocusSystemOnMap {
                                        system_name: rep.system_name.clone(),
                                    });
                                }
                                let hop_str = rep
                                    .hops_from_pilot
                                    .map(|h| format!("{}j", h))
                                    .unwrap_or_else(|| "?j".to_string());
                                ui.label(RichText::new(hop_str).color(theme::HUD_AMBER));
                                if rep.has_cyno {
                                    ui.label(RichText::new("CYNO").color(theme::CARTEL_ALERT).strong());
                                }
                                if rep.has_bubble {
                                    ui.label(RichText::new("BUBBLE").color(theme::HUD_AMBER).strong());
                                }
                                ui.label(format!("~{} hostiles", rep.pilot_count));
                            });
                            if !rep.ship_classes.is_empty() {
                                ui.label(
                                    RichText::new(format!("Ships: {}", rep.ship_classes.join(", ")))
                                        .color(theme::BONE_IVORY)
                                        .small(),
                                );
                            }
                            ui.label(RichText::new(&rep.raw_message).color(theme::BONE_MUTED).small());
                        });
                    ui.add_space(4.0);
                }
            });

        cols[1].label(
            RichText::new(format!("Live Intel Stream ({} events)", intel.reports.len()))
                .color(theme::HUD_AMBER)
                .strong(),
        );
        let filter_low = state.filter_text.trim().to_lowercase();
        ScrollArea::vertical()
            .id_salt("intel_feed_scroll")
            .max_height(cols[1].available_height() - 10.0)
            .show(&mut cols[1], |ui| {
                for rep in &intel.reports {
                    if !filter_low.is_empty()
                        && !rep.system_name.to_lowercase().contains(&filter_low)
                        && !rep.raw_message.to_lowercase().contains(&filter_low)
                        && !rep.reporter.to_lowercase().contains(&filter_low)
                    {
                        continue;
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&rep.timestamp_str).color(theme::BONE_MUTED).small());
                        ui.label(
                            RichText::new(format!("[{}]", rep.threat_level.as_str()))
                                .color(threat_color(rep.threat_level))
                                .strong()
                                .small(),
                        );
                        ui.label(RichText::new(&rep.system_name).color(theme::BONE_WHITE).strong());
                        ui.label(RichText::new(format!("({}):", rep.reporter)).color(theme::HUD_CYAN).small());
                        ui.label(RichText::new(&rep.raw_message).color(theme::BONE_IVORY));
                    });
                    ui.separator();
                }
            });
    });
}
