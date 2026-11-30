// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 3: D-Scan Analyzer (v1.0-beta stacked layout, zero AI buttons)

use crate::subsystems::dscan::{diff_snapshots, parse_dscan, DScanAnalysis, DScanSnapshotDiff};
use crate::ui::theme;
use egui::{RichText, ScrollArea};

#[derive(Default)]
pub struct DScanTabState {
    pub raw_input: String,
    pub current: DScanAnalysis,
    pub previous: Option<DScanAnalysis>,
    pub last_diff: Option<DScanSnapshotDiff>,
}

pub fn show(ui: &mut egui::Ui, state: &mut DScanTabState) {
    theme::tab_kicker(ui, "D-SCAN");

    // Top Card: Directional Scan Input
    theme::card_frame().show(ui, |ui| {
        ui.label(
            RichText::new("Directional Scan Input (Paste from EVE D-Scan window)")
                .color(theme::BONE_IVORY)
                .small()
                .strong(),
        );
        let resp = ui.add(
            egui::TextEdit::multiline(&mut state.raw_input)
                .desired_width(f32::INFINITY)
                .desired_rows(6)
                .code_editor()
                .hint_text("Paste raw Directional Scan clipboard rows (Ctrl+A -> Ctrl+C in EVE D-Scan window)..."),
        );
        if resp.changed() {
            let new_scan = parse_dscan(&state.raw_input);
            if let Some(ref prev) = state.previous {
                state.last_diff = Some(diff_snapshots(prev, &new_scan));
            }
            state.current = new_scan;
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.add(theme::slate_button("Clear")).clicked() {
                state.raw_input.clear();
                state.current = DScanAnalysis::default();
                state.previous = None;
                state.last_diff = None;
            }
            if ui.add(theme::slate_button("Save Snapshot Baseline")).clicked() {
                state.previous = Some(state.current.clone());
                state.last_diff = None;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::crimson_button("⚡ Analyze D-Scan")).clicked() {
                    let new_scan = parse_dscan(&state.raw_input);
                    if state.current.total_ships > 0 {
                        state.last_diff = Some(diff_snapshots(&state.current, &new_scan));
                        state.previous = Some(state.current.clone());
                    }
                    state.current = new_scan;
                }
            });
        });
    });

    // Bottom Card: Breakdown Matrix Table
    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            theme::status_pill(
                ui,
                &format!("Total Hostiles: {}", state.current.total_ships),
                theme::BONE_WHITE,
                theme::VOID_PANEL,
                theme::GRAPHITE_LIGHT,
            );
            if state.current.total_ships == 0 {
                theme::status_pill(ui, "CLEAR", theme::STATUS_ONLINE, theme::STATUS_ONLINE_BG, theme::STATUS_ONLINE);
            } else {
                theme::status_pill(
                    ui,
                    &format!("ON-GRID: {}", state.current.on_grid_count),
                    theme::CARTEL_ALERT,
                    theme::CARTEL_CRIMSON_DIM,
                    theme::CARTEL_ALERT,
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::slate_button("Copy Breakdown")).clicked() {
                    let summary: Vec<String> = state
                        .current
                        .class_summaries
                        .iter()
                        .map(|cs| {
                            let ships: Vec<String> = cs.ships.iter().map(|(n, q)| format!("{} x{}", n, q)).collect();
                            format!("{} : {} : {}", cs.ship_class, cs.total_count, ships.join(", "))
                        })
                        .collect();
                    ui.ctx().copy_text(summary.join("\n"));
                }
            });
        });

        ui.add_space(4.0);
        let table_h = (ui.available_height() - 10.0).max(160.0);
        theme::well_frame().show(ui, |ui| {
            ui.set_min_size(egui::vec2(ui.available_width(), table_h));
            ScrollArea::vertical()
                .id_salt("dscan_table_scroll")
                .max_height(table_h)
                .show(ui, |ui| {
                    egui::Grid::new("dscan_matrix_grid")
                        .striped(true)
                        .min_col_width(90.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Ship Class / Category").strong());
                            ui.label(RichText::new("Count").strong());
                            ui.label(RichText::new("Vessel Breakdown (Types & Quantities)").strong());
                            ui.end_row();
                            for cs in &state.current.class_summaries {
                                let ships_str: Vec<String> = cs
                                    .ships
                                    .iter()
                                    .map(|(n, q)| format!("{} x{}", n, q))
                                    .collect();
                                ui.label(RichText::new(&cs.ship_class).color(theme::HUD_AMBER).strong());
                                ui.label(RichText::new(cs.total_count.to_string()).color(theme::BONE_WHITE).strong());
                                ui.label(RichText::new(ships_str.join(", ")).color(theme::BONE_IVORY));
                                ui.end_row();
                            }
                        });

                    if let Some(ref diff) = state.last_diff {
                        ui.add_space(10.0);
                        ui.separator();
                        ui.label(RichText::new("Snapshot Diff vs Baseline:").color(theme::HUD_CYAN).strong());
                        if !diff.added.is_empty() {
                            let s: Vec<String> = diff.added.iter().map(|(n, q)| format!("+{} {}", q, n)).collect();
                            ui.label(RichText::new(format!("ARRIVED: {}", s.join(", "))).color(theme::CARTEL_ALERT));
                        }
                        if !diff.removed.is_empty() {
                            let s: Vec<String> = diff.removed.iter().map(|(n, q)| format!("-{} {}", q, n)).collect();
                            ui.label(RichText::new(format!("DEPARTED: {}", s.join(", "))).color(theme::STATUS_ONLINE));
                        }
                    }
                });
        });
    });
}
