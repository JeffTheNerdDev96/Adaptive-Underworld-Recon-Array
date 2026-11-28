// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Rust Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 2: Combat & Threat HUD (Zero AI handovers)

use crate::subsystems::combat::CombatService;
use crate::ui::theme;
use egui::{Color32, ProgressBar, RichText, ScrollArea};

#[derive(Default)]
pub struct CombatTabState {
    pub paste_log_input: String,
}

pub fn show(ui: &mut egui::Ui, state: &mut CombatTabState, combat: &mut CombatService) {
    let m = combat.metrics();

    ui.horizontal(|ui| {
        theme::section_heading(ui, "COMBAT & THREAT HUD");
        ui.separator();
        let lbl = if combat.monitoring_active {
            "⏹ Stop Gamelog Tailer"
        } else {
            "▶ Start Gamelog Tailer"
        };
        if ui.button(lbl).clicked() {
            combat.monitoring_active = !combat.monitoring_active;
        }
        if ui.button("Reset Session").clicked() {
            combat.clear();
        }
    });

    ui.add_space(6.0);

    // Top telemetry cards: Incoming DPS, Outgoing DPS, Active EWAR
    ui.columns(3, |cols| {
        egui::Frame::NONE
            .fill(theme::VOID_PANEL)
            .stroke(egui::Stroke::new(1.0_f32, theme::CARTEL_CRIMSON))
            .inner_margin(8.0)
            .corner_radius(4.0)
            .show(&mut cols[0], |ui| {
                ui.label(RichText::new("INCOMING DPS").color(theme::CARTEL_ALERT).strong());
                ui.label(
                    RichText::new(format!("{:.1} DPS (10s)", m.in_dps_10s))
                        .size(20.0)
                        .color(theme::BONE_WHITE)
                        .strong(),
                );
                ui.label(format!(
                    "30s: {:.1}  |  60s: {:.1}  |  Total: {}",
                    m.in_dps_30s, m.in_dps_60s, m.total_in_dmg
                ));
            });

        egui::Frame::NONE
            .fill(theme::VOID_PANEL)
            .stroke(egui::Stroke::new(1.0_f32, theme::STATUS_ONLINE))
            .inner_margin(8.0)
            .corner_radius(4.0)
            .show(&mut cols[1], |ui| {
                ui.label(RichText::new("OUTGOING DPS").color(theme::STATUS_ONLINE).strong());
                ui.label(
                    RichText::new(format!("{:.1} DPS (10s)", m.out_dps_10s))
                        .size(20.0)
                        .color(theme::BONE_WHITE)
                        .strong(),
                );
                ui.label(format!(
                    "30s: {:.1}  |  60s: {:.1}  |  Total: {}",
                    m.out_dps_30s, m.out_dps_60s, m.total_out_dmg
                ));
            });

        egui::Frame::NONE
            .fill(theme::VOID_PANEL)
            .stroke(egui::Stroke::new(1.0_f32, theme::HUD_AMBER))
            .inner_margin(8.0)
            .corner_radius(4.0)
            .show(&mut cols[2], |ui| {
                ui.label(RichText::new("ACTIVE HOSTILE EWAR (20s)").color(theme::HUD_AMBER).strong());
                if m.active_incoming_ewar.is_empty() {
                    ui.label(RichText::new("CLEAR — No active incoming tackle/EWAR").color(theme::STATUS_ONLINE));
                } else {
                    ui.horizontal_wrapped(|ui| {
                        for ew in &m.active_incoming_ewar {
                            ui.label(
                                RichText::new(format!(" [{}] ", ew))
                                    .background_color(theme::CARTEL_CRIMSON)
                                    .color(theme::BONE_WHITE)
                                    .strong(),
                            );
                        }
                    });
                }
            });
    });

    ui.add_space(6.0);

    // 4-tier Incoming Damage Profile
    egui::Frame::NONE
        .fill(theme::VOID_PANEL)
        .stroke(egui::Stroke::new(1.0_f32, theme::GRAPHITE))
        .inner_margin(8.0)
        .corner_radius(4.0)
        .show(ui, |ui| {
            ui.label(RichText::new("INCOMING DAMAGE PROFILE (60s)").color(theme::HUD_AMBER).strong());
            ui.columns(4, |cols| {
                cols[0].add(
                    ProgressBar::new(m.em_pct)
                        .fill(Color32::from_rgb(0x38, 0xBD, 0xF8))
                        .text(format!("EM {:.0}%", m.em_pct * 100.0)),
                );
                cols[1].add(
                    ProgressBar::new(m.thermal_pct)
                        .fill(Color32::from_rgb(0xEF, 0x44, 0x44))
                        .text(format!("Thermal {:.0}%", m.thermal_pct * 100.0)),
                );
                cols[2].add(
                    ProgressBar::new(m.kinetic_pct)
                        .fill(Color32::from_rgb(0x94, 0xA3, 0xB8))
                        .text(format!("Kinetic {:.0}%", m.kinetic_pct * 100.0)),
                );
                cols[3].add(
                    ProgressBar::new(m.explosive_pct)
                        .fill(Color32::from_rgb(0xF5, 0x9E, 0x0B))
                        .text(format!("Explosive {:.0}%", m.explosive_pct * 100.0)),
                );
            });
        });

    ui.add_space(6.0);

    // Offline paste-log analyzer + Live Event Stream
    ui.horizontal(|ui| {
        ui.label("Paste Gamelog Lines:");
        ui.add(
            egui::TextEdit::singleline(&mut state.paste_log_input)
                .desired_width(420.0)
                .hint_text("[ 2026.11.28 12:00:00 ] (combat) 420 from Hostile [Sabre] - 200mm AutoCannon II - Hits"),
        );
        if ui.button("Parse").clicked() && !state.paste_log_input.trim().is_empty() {
            combat.ingest_text_block(&state.paste_log_input);
            state.paste_log_input.clear();
        }
    });

    ui.separator();
    ui.label(RichText::new("Live Combat & Mining Event Stream").color(theme::HUD_AMBER).strong());
    ScrollArea::vertical()
        .id_salt("combat_event_feed")
        .max_height(ui.available_height() - 8.0)
        .show(ui, |ui| {
            for line in &combat.event_feed {
                let col = if line.contains("INCOMING EWAR") || line.contains("DESTROYED") {
                    theme::CARTEL_ALERT
                } else if line.contains(" IN ") {
                    theme::HUD_AMBER
                } else if line.contains("OUT ") {
                    theme::STATUS_ONLINE
                } else {
                    theme::BONE_IVORY
                };
                ui.label(RichText::new(line).monospace().color(col).small());
            }
        });
}
