// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 4: Fleet Composition & Matchup Analyzer

use crate::subsystems::fleet_comp::{MatchupAssessment, evaluate_matchup, format_role_cell};
use crate::ui::theme;
use egui::{RichText, ScrollArea};

pub struct CompositionTabState {
    pub friendly_input: String,
    pub hostile_input: String,
    pub assessment: MatchupAssessment,
}

impl Default for CompositionTabState {
    fn default() -> Self {
        Self {
            friendly_input: String::new(),
            hostile_input: String::new(),
            assessment: evaluate_matchup("", ""),
        }
    }
}

pub fn show(ui: &mut egui::Ui, state: &mut CompositionTabState) {
    theme::tab_kicker(ui, "COMPOSITION");

    // Top 2-column paste cards
    ui.columns(2, |cols| {
        theme::card_frame().show(&mut cols[0], |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Friendly fleet (Fleet window / overview)")
                        .color(theme::BONE_IVORY)
                        .small()
                        .strong(),
                );
                if !state.assessment.friendly.detected_doctrine.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        theme::status_pill(
                            ui,
                            &state.assessment.friendly.detected_doctrine,
                            theme::STATUS_ONLINE,
                            theme::STATUS_ONLINE_BG,
                            theme::STATUS_ONLINE,
                        );
                    });
                }
            });
            let r = ui.add(
                egui::TextEdit::multiline(&mut state.friendly_input)
                    .desired_width(f32::INFINITY)
                    .desired_rows(5)
                    .code_editor()
                    .hint_text("Paste friendly hulls — fleet window, overview, intel, or a list."),
            );
            if r.changed() {
                state.assessment = evaluate_matchup(&state.friendly_input, &state.hostile_input);
            }
            ui.label(
                RichText::new(format!(
                    "{} hulls · {} unmatched",
                    state.assessment.friendly.total_ships,
                    state.assessment.friendly.unmatched_lines
                ))
                .color(theme::BONE_MUTED)
                .small(),
            );
        });

        theme::card_frame().show(&mut cols[1], |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Hostile D-scan / overview")
                        .color(theme::BONE_IVORY)
                        .small()
                        .strong(),
                );
                if !state.assessment.hostile.detected_doctrine.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        theme::status_pill(
                            ui,
                            &state.assessment.hostile.detected_doctrine,
                            theme::CARTEL_ALERT,
                            theme::CARTEL_CRIMSON_DIM,
                            theme::CARTEL_ALERT,
                        );
                    });
                }
            });
            let r = ui.add(
                egui::TextEdit::multiline(&mut state.hostile_input)
                    .desired_width(f32::INFINITY)
                    .desired_rows(5)
                    .code_editor()
                    .hint_text("Paste hostile D-scan, overview, or intel channel lines."),
            );
            if r.changed() {
                state.assessment = evaluate_matchup(&state.friendly_input, &state.hostile_input);
            }
            ui.label(
                RichText::new(format!(
                    "{} hulls · {} unmatched",
                    state.assessment.hostile.total_ships, state.assessment.hostile.unmatched_lines
                ))
                .color(theme::BONE_MUTED)
                .small(),
            );
        });
    });

    // Full-width Auto-Analyze Matchup button
    if ui
        .add_sized(
            egui::vec2(ui.available_width(), 28.0),
            theme::crimson_button("Auto-Analyze Matchup"),
        )
        .clicked()
    {
        state.assessment = evaluate_matchup(&state.friendly_input, &state.hostile_input);
    }

    // Middle: Tactical breakdown table with per-role hull breakdowns
    ui.label(
        RichText::new("Tactical breakdown")
            .color(theme::BONE_IVORY)
            .small()
            .strong(),
    );
    let f = &state.assessment.friendly;
    let h = &state.assessment.hostile;
    let rows = [
        ("Mainline DPS", f.mainline_dps, h.mainline_dps),
        ("Logistics", f.logistics, h.logistics),
        (
            "Strategic Cruisers (T3C)",
            f.strategic_cruisers,
            h.strategic_cruisers,
        ),
        ("Interdictors / Tackle", f.tackle_dictors, h.tackle_dictors),
        ("T2 Recons / EWAR", f.recons_ewar, h.recons_ewar),
        ("Covert Ops / Bombers", f.covert_ops, h.covert_ops),
        ("Capitals / Supers", f.capitals, h.capitals),
        ("Support / Other", f.support_other, h.support_other),
    ];

    theme::well_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ScrollArea::vertical()
            .id_salt("comp_table")
            .max_height(180.0)
            .show(ui, |ui| {
                egui::Grid::new("comp_delta_grid")
                    .striped(true)
                    .min_col_width(130.0)
                    .show(ui, |ui| {
                        ui.label(RichText::new("Role / Category").strong());
                        ui.label(RichText::new("Friendly (Hulls)").strong());
                        ui.label(RichText::new("Enemy (Hulls)").strong());
                        ui.label(RichText::new("Delta").strong());
                        ui.end_row();
                        for (role, fc, hc) in rows {
                            let delta = fc as isize - hc as isize;
                            let d_col = if delta > 0 {
                                theme::STATUS_ONLINE
                            } else if delta < 0 {
                                theme::CARTEL_ALERT
                            } else {
                                theme::BONE_MUTED
                            };
                            ui.label(role);
                            ui.label(format_role_cell(fc, f.role_hulls.get(role)));
                            ui.label(format_role_cell(hc, h.role_hulls.get(role)));
                            ui.label(RichText::new(format!("{:+}", delta)).color(d_col).strong());
                            ui.end_row();
                        }
                    });
            });
    });

    // Bottom: Engagement assessment & Primary calling order
    ui.label(
        RichText::new("Engagement assessment & Primary priority")
            .color(theme::BONE_IVORY)
            .small()
            .strong(),
    );
    theme::well_frame().show(ui, |ui| {
        let verdict_h = ui.available_height().max(80.0);
        ui.set_min_size(egui::vec2(ui.available_width(), verdict_h));
        ScrollArea::vertical()
            .id_salt("comp_verdict_scroll")
            .max_height(verdict_h)
            .show(ui, |ui| {
                ui.label(
                    RichText::new(&state.assessment.verdict)
                        .color(theme::HUD_AMBER)
                        .strong(),
                );
                for note in &state.assessment.tactical_notes {
                    ui.label(
                        RichText::new(format!("• {}", note))
                            .color(theme::BONE_WHITE)
                            .small(),
                    );
                }
                if !state.assessment.primary_order.is_empty() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Recommended Primary Order:")
                            .color(theme::HUD_CYAN)
                            .strong()
                            .small(),
                    );
                    for step in &state.assessment.primary_order {
                        ui.label(
                            RichText::new(format!("   {}", step))
                                .color(theme::BONE_IVORY)
                                .small(),
                        );
                    }
                }
            });
    });
}
