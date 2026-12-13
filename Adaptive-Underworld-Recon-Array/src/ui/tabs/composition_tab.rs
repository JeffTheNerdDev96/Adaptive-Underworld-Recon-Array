//! Tab 4: Fleet Composition & Matchup Analyzer.
//!
//! Renders side-by-side friendly and hostile fleet composition inputs,
//! a debounced per-role tactical breakdown table, and engagement verdict notes.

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
use egui::{Color32, RichText, ScrollArea};
use std::hash::Hasher;
use std::time::{Duration, Instant};

const COMP_DEBOUNCE_MS: u64 = 150;
const COMP_REPAINT_MS: u64 = 160;

/// Pre-formatted role breakdown row bundled with its signed delta string.
struct CachedRoleDisplay {
    row: PreformattedRoleRow,
    delta_str: String,
}

/// Display metadata for a fleet composition paste card.
struct FleetInputCardSpec<'a> {
    title: &'a str,
    hint: &'a str,
    summary: &'a str,
    doctrine: &'a str,
    pill_fg: Color32,
    pill_bg: Color32,
}

/// Persistent UI state and evaluation caches for the Fleet Composition tab.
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

/// Computes a fast non-cryptographic hash of a fleet input string for change detection.
fn hash_str(s: &str) -> u64 {
    let mut h = FxHasher::default();
    h.write_usize(s.len());
    h.write(s.as_bytes());
    h.finish()
}

/// Computes a compact signature over a `MatchupAssessment` to detect external mutations.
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
    /// Rebuilds the pre-formatted role table and fleet summary strings from `self.assessment`.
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

    /// Evaluates the current friendly and hostile fleet inputs and refreshes display caches.
    fn run_evaluation(&mut self) {
        self.pending_eval_at = None;
        self.assessment = evaluate_matchup(&self.friendly_input, &self.hostile_input);
        self.refresh_cache();
    }
}

/// Synchronizes initial, externally mutated, or debounced fleet composition evaluations.
fn sync_composition_state(ui: &egui::Ui, state: &mut CompositionTabState) {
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
}

/// Renders a single fleet paste card with optional detected doctrine badge and hull summary.
fn show_fleet_input_card(
    ui: &mut egui::Ui,
    input: &mut String,
    spec: FleetInputCardSpec<'_>,
) -> bool {
    let mut changed = false;
    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(spec.title)
                    .color(theme::BONE_IVORY)
                    .small()
                    .strong(),
            );
            if !spec.doctrine.is_empty() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    theme::status_pill(ui, spec.doctrine, spec.pill_fg, spec.pill_bg, spec.pill_fg);
                });
            }
        });
        let resp = theme::bounded_editor(
            ui,
            spec.title,
            5,
            ui.available_width(),
            egui::TextEdit::multiline(input)
                .code_editor()
                .hint_text(spec.hint),
        );
        if resp.changed() {
            changed = true;
        }
        ui.add(
            egui::Label::new(RichText::new(spec.summary).color(theme::BONE_MUTED).small())
                .truncate(),
        )
        .on_hover_text(spec.summary);
    });
    changed
}

/// Renders the top two-column friendly and hostile paste cards and schedules debounced evaluation.
fn show_fleet_input_columns(ui: &mut egui::Ui, state: &mut CompositionTabState) {
    let mut friendly_changed = false;
    let mut hostile_changed = false;

    ui.columns(2, |cols| {
        friendly_changed = show_fleet_input_card(
            &mut cols[0],
            &mut state.friendly_input,
            FleetInputCardSpec {
                title: "Friendly fleet",
                hint: "Paste friendly hulls — fleet window, overview, intel, or a list.",
                summary: &state.cached_friendly_summary,
                doctrine: &state.assessment.friendly.detected_doctrine,
                pill_fg: theme::STATUS_ONLINE,
                pill_bg: theme::STATUS_ONLINE_BG,
            },
        );
        hostile_changed = show_fleet_input_card(
            &mut cols[1],
            &mut state.hostile_input,
            FleetInputCardSpec {
                title: "Hostile fleet",
                hint: "Paste hostile D-scan, overview, or intel channel lines.",
                summary: &state.cached_hostile_summary,
                doctrine: &state.assessment.hostile.detected_doctrine,
                pill_fg: theme::CARTEL_ALERT,
                pill_bg: theme::CARTEL_CRIMSON_DIM,
            },
        );
    });

    if friendly_changed || hostile_changed {
        state.cached_friendly_hash = hash_str(&state.friendly_input);
        state.cached_hostile_hash = hash_str(&state.hostile_input);
        state.pending_eval_at = Some(Instant::now() + Duration::from_millis(COMP_DEBOUNCE_MS));
        ui.ctx()
            .request_repaint_after(Duration::from_millis(COMP_REPAINT_MS));
    }
}

/// Renders the per-role friendly vs. hostile hull count and delta breakdown table.
fn show_tactical_breakdown_table(ui: &mut egui::Ui, state: &CompositionTabState) {
    ui.label(
        RichText::new("Tactical breakdown")
            .color(theme::BONE_IVORY)
            .small()
            .strong(),
    );

    theme::well_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ScrollArea::vertical()
            .id_salt("comp_table")
            .min_scrolled_height(26.)
            .max_height(ui.available_height().max(26.))
            .show(ui, |ui| {
                egui::Grid::new("comp_delta_grid")
                    .striped(true)
                    .min_col_width(36.)
                    .max_col_width((ui.available_width() - 36.) / 4.)
                    .show(ui, |ui| {
                        ui.label(RichText::new("Role / Category").strong());
                        ui.label(RichText::new("Friendly").strong());
                        ui.label(RichText::new("Hostile").strong());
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
}

/// Renders the engagement verdict, tactical notes, and recommended primary calling order.
fn show_engagement_verdict_panel(ui: &mut egui::Ui, state: &CompositionTabState) {
    ui.label(
        RichText::new("Engagement assessment & Primary priority")
            .color(theme::BONE_IVORY)
            .small()
            .strong(),
    );
    theme::well_frame().show(ui, |ui| {
        let verdict_h = ui.available_height().max(26.0);
        ui.set_min_size(egui::vec2(ui.available_width(), verdict_h));
        ScrollArea::vertical()
            .id_salt("comp_verdict_scroll")
            .min_scrolled_height(26.)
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

/// Renders Tab 4: the Fleet Composition & Matchup Analyzer interface.
pub fn show(ui: &mut egui::Ui, state: &mut CompositionTabState) {
    sync_composition_state(ui, state);

    show_fleet_input_columns(ui, state);

    if ui
        .add_sized(
            egui::vec2(ui.available_width(), theme::CONTROL_HEIGHT),
            theme::crimson_button("Auto-Analyze Matchup"),
        )
        .clicked()
    {
        state.run_evaluation();
    }

    // Both result panes use the remaining space. Only overflowing content scrolls.
    let remaining = ui.available_height();
    if ui.available_width() >= 940. || remaining < 300. {
        ui.columns(2, |cols| {
            show_tactical_breakdown_table(&mut cols[0], state);
            show_engagement_verdict_panel(&mut cols[1], state);
        });
    } else {
        let top = remaining * 0.52;
        ui.allocate_ui(egui::vec2(ui.available_width(), top), |ui| {
            ui.set_min_height(top);
            show_tactical_breakdown_table(ui, state);
        });
        show_engagement_verdict_panel(ui, state);
    }
}
