// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Rust Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 3: D-Scan Analyzer with Class Grouping & Snapshot Diffing (Zero AI)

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
    ui.horizontal(|ui| {
        theme::section_heading(ui, "DIRECTIONAL SCANNER (D-SCAN)");
        ui.separator();
        if ui.button("Analyze Scan").clicked() {
            let new_scan = parse_dscan(&state.raw_input);
            if state.current.total_ships > 0 {
                state.last_diff = Some(diff_snapshots(&state.current, &new_scan));
                state.previous = Some(state.current.clone());
            }
            state.current = new_scan;
        }
        if ui.button("Snapshot Diff (Save Baseline)").clicked() {
            state.previous = Some(state.current.clone());
            state.last_diff = None;
        }
        if ui.button("Clear").clicked() {
            state.raw_input.clear();
            state.current = DScanAnalysis::default();
            state.previous = None;
            state.last_diff = None;
        }
    });

    ui.add_space(4.0);

    ui.columns(2, |cols| {
        cols[0].label(RichText::new("Paste EVE D-Scan Clipboard Output:").color(theme::HUD_AMBER).strong());
        ScrollArea::vertical()
            .id_salt("dscan_input_scroll")
            .max_height(cols[0].available_height() - 12.0)
            .show(&mut cols[0], |ui| {
                let resp = ui.add(
                    egui::TextEdit::multiline(&mut state.raw_input)
                        .desired_width(f32::INFINITY)
                        .desired_rows(22)
                        .code_editor()
                        .hint_text("Ctrl+A, Ctrl+C from EVE D-Scan window and paste here..."),
                );
                if resp.changed() {
                    let new_scan = parse_dscan(&state.raw_input);
                    if let Some(ref prev) = state.previous {
                        state.last_diff = Some(diff_snapshots(prev, &new_scan));
                    }
                    state.current = new_scan;
                }
            });

        cols[1].horizontal(|ui| {
            ui.label(
                RichText::new(format!("Total Hulls: {}", state.current.total_ships))
                    .size(16.0)
                    .color(theme::HUD_AMBER)
                    .strong(),
            );
            ui.separator();
            ui.label(
                RichText::new(format!("On-Grid (<=1000km): {}", state.current.on_grid_count))
                    .color(theme::CARTEL_ALERT)
                    .strong(),
            );
        });

        cols[1].separator();

        ScrollArea::vertical()
            .id_salt("dscan_results_scroll")
            .max_height(cols[1].available_height() - 10.0)
            .show(&mut cols[1], |ui| {
                // Class : Count : Specific Ships xQty
                ui.label(RichText::new("Class Breakdown").color(theme::HUD_AMBER).strong());
                for cs in &state.current.class_summaries {
                    let ships_str: Vec<String> = cs
                        .ships
                        .iter()
                        .map(|(n, q)| format!("{} x{}", n, q))
                        .collect();
                    egui::Frame::NONE
                        .fill(theme::VOID_PANEL)
                        .stroke(egui::Stroke::new(1.0_f32, theme::GRAPHITE))
                        .inner_margin(5.0)
                        .corner_radius(4.0)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(&cs.ship_class).color(theme::HUD_AMBER).strong());
                                ui.label(RichText::new(format!(": {} :", cs.total_count)).color(theme::BONE_WHITE).strong());
                                ui.label(RichText::new(ships_str.join(", ")).color(theme::BONE_IVORY));
                            });
                        });
                    ui.add_space(3.0);
                }

                if let Some(ref diff) = state.last_diff {
                    ui.add_space(8.0);
                    ui.label(RichText::new("Snapshot Diff vs Previous").color(theme::HUD_CYAN).strong());
                    if !diff.added.is_empty() {
                        let s: Vec<String> = diff.added.iter().map(|(n, q)| format!("+{} {}", q, n)).collect();
                        ui.label(RichText::new(format!("ARRIVED: {}", s.join(", "))).color(theme::CARTEL_ALERT));
                    }
                    if !diff.removed.is_empty() {
                        let s: Vec<String> = diff.removed.iter().map(|(n, q)| format!("-{} {}", q, n)).collect();
                        ui.label(RichText::new(format!("DEPARTED: {}", s.join(", "))).color(theme::STATUS_ONLINE));
                    }
                    if diff.added.is_empty() && diff.removed.is_empty() {
                        ui.label(RichText::new("No grid change detected.").color(theme::BONE_MUTED));
                    }
                }
            });
    });
}
