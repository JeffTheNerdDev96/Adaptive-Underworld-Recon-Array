// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 4: Fleet Composition & Matchup Analyzer

use crate::core::fast_hash::FxHasher;
use crate::subsystems::fleet_comp::{
    FleetBreakdown, MatchupAssessment, PreformattedRoleRow, evaluate_matchup,
    preformat_matchup_role_rows,
};
use crate::ui::theme;
use egui::{RichText, ScrollArea};
use std::hash::Hasher;
use std::time::{Duration, Instant};

const COMP_DEBOUNCE_MS: u64 = 150;
const COMP_REPAINT_MS: u64 = 160;

struct CachedRoleDisplay {
    row: PreformattedRoleRow,
    delta_str: String,
}

pub struct CompositionTabState {
    pub friendly_input: String,
    pub hostile_input: String,
    pub assessment: MatchupAssessment,
    initialized: bool,
    pending_eval_at: Option<Instant>,
    cached_friendly_hash: u64,
    cached_hostile_hash: u64,
    cached_assessment_sig: u64,
    cached_role_rows: Vec<CachedRoleDisplay>,
    cached_friendly_summary: String,
    cached_hostile_summary: String,
}

impl Default for CompositionTabState {
    fn default() -> Self {
        Self {
            friendly_input: String::new(),
            hostile_input: String::new(),
            assessment: MatchupAssessment {
                friendly: FleetBreakdown::default(),
                hostile: FleetBreakdown::default(),
                verdict: "Paste friendly and/or hostile fleet compositions to evaluate."
                    .to_string(),
                recon_threat_level: "None".to_string(),
                logi_to_dps_summary: "Logi-to-DPS (incl. T3C): Friendly 0:0 vs Hostile 0:0"
                    .to_string(),
                primary_order: Vec::new(),
                tactical_notes: Vec::new(),
            },
            initialized: false,
            pending_eval_at: None,
            cached_friendly_hash: 0,
            cached_hostile_hash: 0,
            cached_assessment_sig: 0,
            cached_role_rows: Vec::new(),
            cached_friendly_summary: String::new(),
            cached_hostile_summary: String::new(),
        }
    }
}

fn hash_str(s: &str) -> u64 {
    let mut h = FxHasher::default();
    h.write_usize(s.len());
    h.write(s.as_bytes());
    h.finish()
}

fn assessment_signature(a: &MatchupAssessment) -> u64 {
    let mut h = FxHasher::default();
    h.write_usize(a.friendly.total_ships);
    h.write_usize(a.friendly.unmatched_lines);
    h.write_usize(a.friendly.mainline_dps);
    h.write_usize(a.friendly.logistics);
    h.write_usize(a.friendly.strategic_cruisers);
    h.write_usize(a.friendly.tackle_dictors);
    h.write_usize(a.friendly.recons_ewar);
    h.write_usize(a.friendly.covert_ops);
    h.write_usize(a.friendly.capitals);
    h.write_usize(a.friendly.support_other);
    h.write_usize(a.hostile.total_ships);
    h.write_usize(a.hostile.unmatched_lines);
    h.write_usize(a.hostile.mainline_dps);
    h.write_usize(a.hostile.logistics);
    h.write_usize(a.hostile.strategic_cruisers);
    h.write_usize(a.hostile.tackle_dictors);
    h.write_usize(a.hostile.recons_ewar);
    h.write_usize(a.hostile.covert_ops);
    h.write_usize(a.hostile.capitals);
    h.write_usize(a.hostile.support_other);
    h.write_usize(a.verdict.len());
    h.write(a.verdict.as_bytes());
    h.write_usize(a.primary_order.len());
    h.write_usize(a.tactical_notes.len());
    h.finish()
}

impl CompositionTabState {
    pub fn refresh_cache(&mut self) {
        self.initialized = true;
        self.cached_friendly_hash = hash_str(&self.friendly_input);
        self.cached_hostile_hash = hash_str(&self.hostile_input);
        self.cached_assessment_sig = assessment_signature(&self.assessment);
        self.cached_role_rows = preformat_matchup_role_rows(&self.assessment)
            .into_iter()
            .map(|row| {
                let delta_str = format!("{:+}", row.delta);
                CachedRoleDisplay { row, delta_str }
            })
            .collect();
        self.cached_friendly_summary = format!(
            "{} hulls · {} unmatched",
            self.assessment.friendly.total_ships, self.assessment.friendly.unmatched_lines
        );
        self.cached_hostile_summary = format!(
            "{} hulls · {} unmatched",
            self.assessment.hostile.total_ships, self.assessment.hostile.unmatched_lines
        );
    }

    fn run_evaluation(&mut self) {
        self.pending_eval_at = None;
        self.assessment = evaluate_matchup(&self.friendly_input, &self.hostile_input);
        self.refresh_cache();
    }
}

pub fn show(ui: &mut egui::Ui, state: &mut CompositionTabState) {
    let cur_sig = assessment_signature(&state.assessment);
    let cur_f_hash = hash_str(&state.friendly_input);
    let cur_h_hash = hash_str(&state.hostile_input);

    if !state.initialized {
        if !state.friendly_input.is_empty() || !state.hostile_input.is_empty() {
            if cur_sig == assessment_signature(&CompositionTabState::default().assessment) {
                state.run_evaluation();
            } else {
                state.refresh_cache();
            }
        } else {
            state.refresh_cache();
        }
    } else if cur_sig != state.cached_assessment_sig {
        // External mutation (e.g. SendDScanToHostileComp in app.rs) updated assessment directly.
        state.pending_eval_at = None;
        state.refresh_cache();
    } else if let Some(deadline) = state.pending_eval_at {
        if Instant::now() >= deadline {
            state.run_evaluation();
        } else {
            ui.ctx()
                .request_repaint_after(Duration::from_millis(COMP_REPAINT_MS));
        }
    } else if cur_f_hash != state.cached_friendly_hash || cur_h_hash != state.cached_hostile_hash {
        // External input change without assessment update
        state.run_evaluation();
    }

    theme::tab_kicker(ui, "COMPOSITION");

    // Top 2-column paste cards
    let mut friendly_changed = false;
    let mut hostile_changed = false;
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
                friendly_changed = true;
            }
            ui.label(
                RichText::new(&state.cached_friendly_summary)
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
                hostile_changed = true;
            }
            ui.label(
                RichText::new(&state.cached_hostile_summary)
                    .color(theme::BONE_MUTED)
                    .small(),
            );
        });
    });

    if friendly_changed || hostile_changed {
        state.cached_friendly_hash = hash_str(&state.friendly_input);
        state.cached_hostile_hash = hash_str(&state.hostile_input);
        state.pending_eval_at = Some(Instant::now() + Duration::from_millis(COMP_DEBOUNCE_MS));
        ui.ctx()
            .request_repaint_after(Duration::from_millis(COMP_REPAINT_MS));
    }

    // Full-width Auto-Analyze Matchup button
    if ui
        .add_sized(
            egui::vec2(ui.available_width(), 28.0),
            theme::crimson_button("Auto-Analyze Matchup"),
        )
        .clicked()
    {
        state.run_evaluation();
    }

    // Middle: Tactical breakdown table with cached pre-formatted per-role hull breakdowns
    ui.label(
        RichText::new("Tactical breakdown")
            .color(theme::BONE_IVORY)
            .small()
            .strong(),
    );

    theme::well_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ScrollArea::both()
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
                        for item in &state.cached_role_rows {
                            let d_col = if item.row.delta > 0 {
                                theme::STATUS_ONLINE
                            } else if item.row.delta < 0 {
                                theme::CARTEL_ALERT
                            } else {
                                theme::BONE_MUTED
                            };
                            ui.label(item.row.role);
                            ui.label(&item.row.friendly_cell);
                            ui.label(&item.row.hostile_cell);
                            ui.label(RichText::new(&item.delta_str).color(d_col).strong());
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
