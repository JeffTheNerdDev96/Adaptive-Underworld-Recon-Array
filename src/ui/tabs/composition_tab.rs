// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Rust Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 4: Fleet Composition Analyzer (Friendly vs. Hostile)

use crate::subsystems::fleet_comp::{evaluate_matchup, FleetBreakdown, MatchupAssessment};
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

fn render_breakdown_card(ui: &mut egui::Ui, title: &str, accent: egui::Color32, fb: &FleetBreakdown) {
    egui::Frame::NONE
        .fill(theme::VOID_PANEL)
        .stroke(egui::Stroke::new(1.0_f32, accent))
        .inner_margin(8.0)
        .corner_radius(4.0)
        .show(ui, |ui| {
            ui.label(RichText::new(format!("{} ({} ships)", title, fb.total_ships)).color(accent).strong());
            egui::Grid::new(format!("grid_{}", title)).striped(true).show(ui, |ui| {
                ui.label("Mainline DPS:"); ui.label(fb.mainline_dps.to_string()); ui.end_row();
                ui.label("Logistics:"); ui.label(fb.logistics.to_string()); ui.end_row();
                ui.label("Strategic Cruisers (T3C):"); ui.label(fb.strategic_cruisers.to_string()); ui.end_row();
                ui.label("Interdictors / Tackle:"); ui.label(fb.tackle_dictors.to_string()); ui.end_row();
                ui.label("T2 Recons / EWAR:"); ui.label(fb.recons_ewar.to_string()); ui.end_row();
                ui.label("Covert Ops / Bombers:"); ui.label(fb.covert_ops.to_string()); ui.end_row();
                ui.label("Capitals / Supers:"); ui.label(fb.capitals.to_string()); ui.end_row();
                ui.label("Support / Other:"); ui.label(fb.support_other.to_string()); ui.end_row();
            });
        });
}

pub fn show(ui: &mut egui::Ui, state: &mut CompositionTabState) {
    ui.horizontal(|ui| {
        theme::section_heading(ui, "FLEET COMPOSITION & MATCHUP ANALYZER");
        ui.separator();
        if ui.button("Evaluate Matchup").clicked() {
            state.assessment = evaluate_matchup(&state.friendly_input, &state.hostile_input);
        }
        if ui.button("Clear").clicked() {
            state.friendly_input.clear();
            state.hostile_input.clear();
            state.assessment = evaluate_matchup("", "");
        }
    });

    ui.add_space(4.0);

    ui.columns(2, |cols| {
        cols[0].label(RichText::new("Friendly Fleet (Fleet Comp / D-Scan):").color(theme::STATUS_ONLINE).strong());
        let r1 = cols[0].add(
            egui::TextEdit::multiline(&mut state.friendly_input)
                .desired_width(f32::INFINITY)
                .desired_rows(8)
                .code_editor(),
        );
        cols[1].label(RichText::new("Hostile Fleet (D-Scan / Intel):").color(theme::CARTEL_ALERT).strong());
        let r2 = cols[1].add(
            egui::TextEdit::multiline(&mut state.hostile_input)
                .desired_width(f32::INFINITY)
                .desired_rows(8)
                .code_editor(),
        );
        if r1.changed() || r2.changed() {
            state.assessment = evaluate_matchup(&state.friendly_input, &state.hostile_input);
        }
    });

    ui.add_space(6.0);

    // Verdict banner
    egui::Frame::NONE
        .fill(theme::BURNT_IRON)
        .stroke(egui::Stroke::new(1.0_f32, theme::HUD_AMBER))
        .inner_margin(8.0)
        .corner_radius(4.0)
        .show(ui, |ui| {
            ui.label(RichText::new(&state.assessment.verdict).color(theme::HUD_AMBER).strong());
            for note in &state.assessment.tactical_notes {
                ui.label(RichText::new(format!("• {}", note)).color(theme::BONE_WHITE));
            }
        });

    ui.add_space(6.0);

    ScrollArea::vertical().id_salt("comp_breakdown").show(ui, |ui| {
        ui.columns(2, |cols| {
            render_breakdown_card(&mut cols[0], "FRIENDLY FLEET", theme::STATUS_ONLINE, &state.assessment.friendly);
            render_breakdown_card(&mut cols[1], "HOSTILE FLEET", theme::CARTEL_ALERT, &state.assessment.hostile);
        });
    });
}
