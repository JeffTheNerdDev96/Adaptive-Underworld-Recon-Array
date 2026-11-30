// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 2: Combat Threat HUD (v1.0-beta layout, zero AI buttons)

use crate::subsystems::combat::CombatService;
use crate::ui::theme;
use egui::{Color32, ProgressBar, RichText, ScrollArea, Stroke};

#[derive(Default)]
pub struct CombatTabState {
    pub paste_log_input: String,
}

fn damage_bar_row(ui: &mut egui::Ui, label: &str, pct: f32, col: Color32) {
    ui.horizontal(|ui| {
        egui::Frame::NONE
            .fill(theme::VOID_PANEL)
            .stroke(Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT))
            .inner_margin(egui::Margin::symmetric(8, 3))
            .corner_radius(egui::CornerRadius::same(4))
            .show(ui, |ui| {
                ui.label(RichText::new(label).color(col).strong().small());
            });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            egui::Frame::NONE
                .fill(theme::VOID_PANEL)
                .stroke(Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT))
                .inner_margin(egui::Margin::symmetric(8, 3))
                .corner_radius(egui::CornerRadius::same(4))
                .show(ui, |ui| {
                    ui.label(RichText::new(format!("{:.1}%", pct * 100.0)).color(theme::BONE_WHITE).small());
                });
        });
    });
    ui.add(ProgressBar::new(pct).desired_height(6.0).fill(col));
    ui.add_space(4.0);
}

pub fn show(ui: &mut egui::Ui, state: &mut CombatTabState, combat: &mut CombatService) {
    let m = combat.metrics();

    // Top compact telemetry strip matching v1.0-beta (no AI Counter-Tactics button)
    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let (st_txt, st_fg, st_bg) = if combat.monitoring_active {
                ("STATUS: WATCHING", theme::STATUS_ONLINE, theme::STATUS_ONLINE_BG)
            } else {
                ("STATUS: STANDBY", theme::STATUS_ONLINE, theme::VOID_PANEL)
            };
            let st_btn = egui::Button::new(RichText::new(st_txt).color(st_fg).strong().small())
                .fill(st_bg)
                .stroke(Stroke::new(1.0_f32, st_fg));
            if ui.add(st_btn).clicked() {
                combat.monitoring_active = !combat.monitoring_active;
            }

            theme::status_pill(
                ui,
                &format!("Incoming DPS (10s / 60s): {:.1} / {:.1}", m.in_dps_10s, m.in_dps_60s),
                theme::CARTEL_ALERT,
                theme::VOID_PANEL,
                theme::GRAPHITE_LIGHT,
            );
            theme::status_pill(
                ui,
                &format!("Outgoing DPS (10s / 60s): {:.1} / {:.1}", m.out_dps_10s, m.out_dps_60s),
                theme::STATUS_ONLINE,
                theme::VOID_PANEL,
                theme::GRAPHITE_LIGHT,
            );
            theme::status_pill(
                ui,
                &format!("Total Dealt / Taken: {} / {}", m.total_out_dmg, m.total_in_dmg),
                theme::BONE_IVORY,
                theme::VOID_PANEL,
                theme::GRAPHITE_LIGHT,
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::slate_button("RESET")).clicked() {
                    combat.clear();
                }
                if ui.add(theme::slate_button("SIMULATE (DEMO)")).clicked() {
                    let demo = "[ 2026.11.30 12:00:01 ] (combat) 412 from HostilePilot [Sabre] - 200mm AutoCannon II - Hits\n\
                                [ 2026.11.30 12:00:02 ] (combat) 285 from AngelScout [Dramiel] - Heavy Pulse Laser II - Penetrates\n\
                                [ 2026.11.30 12:00:03 ] (combat) 510 to HostilePilot - 200mm AutoCannon II - Smashes\n\
                                [ 2026.11.30 12:00:04 ] (combat) Warp scramble attempt from HostilePilot to you";
                    combat.ingest_text_block(demo);
                }
            });
        });
    });

    // Middle 2-column split: Damage Profile (left) + Active EWAR Table (right)
    ui.columns(2, |cols| {
        theme::card_frame().show(&mut cols[0], |ui| {
            ui.set_min_height(195.0);
            ui.label(
                RichText::new("INCOMING DAMAGE PROFILE (60s Window)")
                    .color(theme::BONE_WHITE)
                    .strong()
                    .small(),
            );
            ui.separator();
            damage_bar_row(ui, "EM (Shield Pierce)", m.em_pct, theme::HUD_CYAN);
            damage_bar_row(ui, "Thermal (Armor Burn)", m.thermal_pct, theme::ARMOR_ORANGE);
            damage_bar_row(ui, "Kinetic (Rail/Missile)", m.kinetic_pct, theme::HULL_GRAY);
            damage_bar_row(ui, "Explosive (Artillery)", m.explosive_pct, theme::CARTEL_ALERT);
        });

        theme::card_frame().show(&mut cols[1], |ui| {
            ui.set_min_height(195.0);
            ui.label(
                RichText::new("⚠ ACTIVE EWAR & HOSTILE TACKLE")
                    .color(theme::HUD_AMBER)
                    .strong()
                    .small(),
            );
            ui.separator();
            theme::well_frame().show(ui, |ui| {
                ui.set_min_size(egui::vec2(ui.available_width(), 150.0));
                ScrollArea::vertical()
                    .id_salt("combat_ewar_table")
                    .max_height(150.0)
                    .show(ui, |ui| {
                        egui::Grid::new("ewar_grid")
                            .striped(true)
                            .min_col_width(80.0)
                            .show(ui, |ui| {
                                ui.label(RichText::new("Hostile Attacker").strong().small());
                                ui.label(RichText::new("EWAR Debuff").strong().small());
                                ui.label(RichText::new("Direction").strong().small());
                                ui.label(RichText::new("Time").strong().small());
                                ui.end_row();
                                for e in combat.ewar_log.iter().rev().take(20) {
                                    ui.label(RichText::new(&e.attacker).small());
                                    ui.label(RichText::new(&e.ewar_type).color(theme::CARTEL_ALERT).strong().small());
                                    ui.label(RichText::new(if e.is_incoming { "INCOMING" } else { "OUTGOING" }).small());
                                    ui.label(RichText::new(&e.time_str).color(theme::BONE_MUTED).small());
                                    ui.end_row();
                                }
                            });
                    });
            });
        });
    });

    // Bottom full-width card: LIVE COMBAT & GAMELOG EVENT STREAM
    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("LIVE COMBAT & GAMELOG EVENT STREAM")
                    .color(theme::BONE_WHITE)
                    .strong()
                    .small(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::slate_button("Parse Line")).clicked() && !state.paste_log_input.trim().is_empty() {
                    combat.ingest_text_block(&state.paste_log_input);
                    state.paste_log_input.clear();
                }
                ui.add(
                    egui::TextEdit::singleline(&mut state.paste_log_input)
                        .desired_width(300.0)
                        .hint_text("Paste gamelog line to test..."),
                );
            });
        });
        ui.separator();

        let stream_h = (ui.available_height() - 12.0).max(120.0);
        theme::well_frame().show(ui, |ui| {
            ui.set_min_size(egui::vec2(ui.available_width(), stream_h));
            ScrollArea::vertical()
                .id_salt("combat_stream_grid")
                .max_height(stream_h)
                .show(ui, |ui| {
                    egui::Grid::new("combat_volleys_grid")
                        .striped(true)
                        .min_col_width(85.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Time").strong().small());
                            ui.label(RichText::new("Direction").strong().small());
                            ui.label(RichText::new("Amount").strong().small());
                            ui.label(RichText::new("Attacker / Source").strong().small());
                            ui.label(RichText::new("Weapon / Ammo").strong().small());
                            ui.label(RichText::new("Type").strong().small());
                            ui.label(RichText::new("Quality").strong().small());
                            ui.end_row();
                            for v in combat.volleys.iter().rev().take(100) {
                                let col = if v.is_incoming {
                                    theme::HUD_AMBER
                                } else {
                                    theme::STATUS_ONLINE
                                };
                                ui.label(RichText::new(&v.time_str).color(theme::BONE_MUTED).small());
                                ui.label(RichText::new(if v.is_incoming { "INCOMING" } else { "OUTGOING" }).color(col).strong().small());
                                ui.label(RichText::new(v.amount.to_string()).color(col).strong().small());
                                ui.label(RichText::new(if v.is_incoming { &v.attacker } else { &v.target }).small());
                                ui.label(RichText::new(&v.weapon).small());
                                ui.label(RichText::new(v.damage_type.as_str()).small());
                                ui.label(RichText::new(&v.quality).color(theme::BONE_MUTED).small());
                                ui.end_row();
                            }
                        });
                });
        });
    });
}
