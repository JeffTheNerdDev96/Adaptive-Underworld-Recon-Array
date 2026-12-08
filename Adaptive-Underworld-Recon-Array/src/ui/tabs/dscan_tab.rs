// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 3: Directional Scanner (D-Scan) Analyzer

use crate::core::alerts::read_system_clipboard_text;
use crate::core::events::{AppEvent, EventBus};
use crate::subsystems::dscan::{
    DScanAnalysis, DScanSnapshotDiff, DScanThreatVerdict, diff_snapshots, format_distance_au,
    parse_dscan,
};
use crate::ui::theme;
use egui::{Color32, RichText, ScrollArea};

#[derive(Default)]
pub struct DScanTabState {
    pub raw_input: String,
    pub last_analyzed_text: String,
    pub current: DScanAnalysis,
    pub previous: Option<DScanAnalysis>,
    pub last_diff: Option<DScanSnapshotDiff>,
}

fn verdict_colors(v: DScanThreatVerdict) -> (Color32, Color32) {
    match v {
        DScanThreatVerdict::Clear => (theme::STATUS_ONLINE, theme::STATUS_ONLINE_BG),
        DScanThreatVerdict::Yellow => (
            Color32::from_rgb(0xFA, 0xCC, 0x15),
            Color32::from_rgb(0x26, 0x20, 0x0A),
        ),
        DScanThreatVerdict::Amber => (theme::HUD_AMBER, Color32::from_rgb(0x2B, 0x1B, 0x0B)),
        DScanThreatVerdict::Red => (
            Color32::from_rgb(0xFB, 0x92, 0x3C),
            Color32::from_rgb(0x2B, 0x16, 0x0B),
        ),
        DScanThreatVerdict::Critical => (theme::CARTEL_ALERT, Color32::from_rgb(0x2E, 0x10, 0x10)),
    }
}

fn run_dscan_analysis(state: &mut DScanTabState) {
    let new_scan = parse_dscan(&state.raw_input);
    if let Some(ref prev) = state.previous {
        state.last_diff = Some(diff_snapshots(prev, &new_scan));
    } else if state.current.total_ships > 0 && state.raw_input != state.last_analyzed_text {
        state.last_diff = Some(diff_snapshots(&state.current, &new_scan));
    }
    state.last_analyzed_text = state.raw_input.clone();
    state.current = new_scan;
}

pub fn show(ui: &mut egui::Ui, state: &mut DScanTabState, bus: &EventBus) {
    theme::tab_kicker(ui, "D-SCAN");

    // Top Card: Directional Scan Input
    theme::card_frame().show(ui, |ui| {
        ui.label(
            RichText::new("Directional Scan Input (Paste from EVE D-Scan window, or comma/free-text list)")
                .color(theme::BONE_IVORY)
                .small()
                .strong(),
        );
        let resp = ui.add(
            egui::TextEdit::multiline(&mut state.raw_input)
                .desired_width(f32::INFINITY)
                .desired_rows(6)
                .code_editor()
                .hint_text("Paste raw Directional Scan clipboard rows, '5x Sabre, 3x Muninn', or '8 Muninn'..."),
        );
        if resp.changed() {
            run_dscan_analysis(state);
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui.add(theme::slate_button("📋 Paste Clipboard")).clicked()
                && let Some(clip) = read_system_clipboard_text() {
                    state.raw_input = clip;
                    run_dscan_analysis(state);
                }
            if ui.add(theme::slate_button("Clear")).clicked() {
                state.raw_input.clear();
                state.last_analyzed_text.clear();
                state.current = DScanAnalysis::default();
                state.previous = None;
                state.last_diff = None;
            }
            if ui.add(theme::slate_button("Save Snapshot Baseline")).clicked() {
                state.previous = Some(state.current.clone());
                state.last_diff = None;
            }
            if state.current.total_ships > 0
                && ui.add(theme::slate_button("Send to Hostile Comp ->")).clicked()
            {
                bus.publish(AppEvent::SendDScanToHostileComp {
                    raw_text: state.raw_input.clone(),
                });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::crimson_button("⚡ Analyze D-Scan")).clicked()
                    && state.raw_input != state.last_analyzed_text {
                        run_dscan_analysis(state);
                    }
            });
        });
    });

    // Bottom Card: 5-Tier Threat Verdict + Range Brackets + Breakdown Matrix + Snapshot Diff
    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let (v_fg, v_bg) = verdict_colors(state.current.threat_verdict);
            theme::status_pill(ui, state.current.threat_verdict.label(), v_fg, v_bg, v_fg);
            theme::status_pill(
                ui,
                &format!("Total Hostiles: {}", state.current.total_ships),
                theme::BONE_WHITE,
                theme::VOID_PANEL,
                theme::GRAPHITE_LIGHT,
            );
            if state.current.total_ships > 0 {
                let rb = &state.current.range_brackets;
                theme::status_pill(
                    ui,
                    &format!(
                        "Point <=20km: {} | Grid: {} | Off-Grid: {}",
                        rb.point_le_20km, rb.grid_20_150km, rb.off_grid_gt_150km
                    ),
                    theme::HUD_CYAN,
                    theme::VOID_PANEL,
                    theme::GRAPHITE_LIGHT,
                );
                if state.current.closest_ship_au.is_some() {
                    theme::status_pill(
                        ui,
                        &format!(
                            "Closest: {}",
                            format_distance_au(state.current.closest_ship_au)
                        ),
                        theme::HUD_AMBER,
                        theme::VOID_PANEL,
                        theme::GRAPHITE_LIGHT,
                    );
                }
            }
            for (obj, cnt) in &state.current.tactical_objects {
                theme::status_pill(
                    ui,
                    &format!("⚠ {} x{}", obj, cnt),
                    theme::HUD_AMBER,
                    theme::CARTEL_CRIMSON_DIM,
                    theme::HUD_AMBER,
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::slate_button("Copy Breakdown")).clicked() {
                    let summary: Vec<String> = state
                        .current
                        .class_summaries
                        .iter()
                        .map(|cs| {
                            let ships: Vec<String> = cs
                                .ships
                                .iter()
                                .map(|(n, q, _)| {
                                    if *q > 1 {
                                        format!("{} x{}", n, q)
                                    } else {
                                        n.clone()
                                    }
                                })
                                .collect();
                            format!(
                                "{} : {} : {}",
                                cs.ship_class,
                                cs.total_count,
                                ships.join(", ")
                            )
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
                        .min_col_width(82.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Ship Class / Category").strong());
                            ui.label(RichText::new("Threat").strong());
                            ui.label(RichText::new("Count").strong());
                            ui.label(RichText::new("Closest").strong());
                            ui.label(
                                RichText::new("Vessel Breakdown (Types & Quantities)").strong(),
                            );
                            ui.end_row();
                            for cs in &state.current.class_summaries {
                                let ships_str: Vec<String> = cs
                                    .ships
                                    .iter()
                                    .map(|(n, q, _)| {
                                        if *q > 1 {
                                            format!("{} x{}", n, q)
                                        } else {
                                            n.clone()
                                        }
                                    })
                                    .collect();
                                ui.label(
                                    RichText::new(&cs.ship_class)
                                        .color(theme::HUD_AMBER)
                                        .strong(),
                                );
                                ui.label(
                                    RichText::new(&cs.threat_classification)
                                        .color(theme::CARTEL_ALERT)
                                        .small(),
                                );
                                ui.label(
                                    RichText::new(cs.total_count.to_string())
                                        .color(theme::BONE_WHITE)
                                        .strong(),
                                );
                                ui.label(
                                    RichText::new(format_distance_au(cs.closest_au))
                                        .color(theme::HUD_CYAN),
                                );
                                ui.label(
                                    RichText::new(ships_str.join(", ")).color(theme::BONE_IVORY),
                                );
                                ui.end_row();
                            }
                        });

                    if let Some(ref diff) = state.last_diff {
                        ui.add_space(10.0);
                        ui.separator();
                        ui.label(
                            RichText::new(format!(
                                "Snapshot Diff vs Baseline (Δt {:.1}s):",
                                diff.time_delta_sec
                            ))
                            .color(theme::HUD_CYAN)
                            .strong(),
                        );
                        if diff.added.is_empty() && diff.removed.is_empty() {
                            ui.label(
                                RichText::new("Δ Grid Stable (No Changes)")
                                    .color(theme::STATUS_ONLINE),
                            );
                        } else {
                            if !diff.added.is_empty() {
                                let s: Vec<String> = diff
                                    .added
                                    .iter()
                                    .map(|(n, q)| format!("+{} {}", q, n))
                                    .collect();
                                ui.label(
                                    RichText::new(format!("ARRIVED: {}", s.join(", ")))
                                        .color(theme::CARTEL_ALERT),
                                );
                            }
                            if !diff.removed.is_empty() {
                                let s: Vec<String> = diff
                                    .removed
                                    .iter()
                                    .map(|(n, q)| format!("-{} {}", q, n))
                                    .collect();
                                ui.label(
                                    RichText::new(format!("DEPARTED: {}", s.join(", ")))
                                        .color(theme::STATUS_ONLINE),
                                );
                            }
                        }
                    }
                });
        });
    });
}
