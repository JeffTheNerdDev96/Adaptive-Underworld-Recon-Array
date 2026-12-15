// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================

//! Tab 3: Directional Scanner (D-Scan) Analyzer UI.
//!
//! Provides debounced parsing of pasted EVE D-Scan rows or free-text fleet
//! compositions, a five-tier threat verdict banner with range brackets, a
//! ship-class breakdown matrix, and baseline snapshot diffing.

use crate::core::alerts::read_system_clipboard_text;
use crate::core::events::{AppEvent, EventBus};
use crate::core::fast_hash::FxHasher;
use crate::subsystems::dscan::{
    DScanAnalysis, DScanSnapshotDiff, DScanThreatVerdict, diff_snapshots, format_distance_au,
    parse_dscan,
};
use crate::ui::theme;
use egui::{Color32, RichText, ScrollArea};
use std::fmt::Write as _;
use std::hash::Hasher;
use std::time::{Duration, Instant};

const DSCAN_DEBOUNCE_MS: u64 = 150;
const DSCAN_REPAINT_MS: u64 = 160;

/// Pre-formatted display strings for a single ship-class breakdown row.
struct CachedDScanRow {
    ship_class: String,
    threat_classification: String,
    count_str: String,
    closest_str: String,
    ships_str: String,
}

/// Cached UI strings rebuilt only when the parsed D-Scan analysis changes.
#[derive(Default)]
struct CachedDScanStrings {
    total_hostiles_label: String,
    brackets_label: String,
    closest_label: String,
    tactical_pills: Vec<String>,
    class_rows: Vec<CachedDScanRow>,
    copy_breakdown: String,
    diff_header: String,
    diff_added: String,
    diff_removed: String,
}

/// Persistent UI state for the Directional Scanner analyzer tab.
pub struct DScanTabState {
    /// Raw text pasted into the D-Scan input editor.
    pub raw_input: String,
    /// Hash of the most recently analyzed input text.
    pub last_analyzed_hash: u64,
    /// Latest parsed D-Scan analysis.
    pub current: DScanAnalysis,
    /// Optional saved baseline snapshot used for diff comparison.
    pub previous: Option<DScanAnalysis>,
    /// Most recent diff computed against the baseline or prior scan.
    pub last_diff: Option<DScanSnapshotDiff>,
    pending_eval_at: Option<Instant>,
    cached: CachedDScanStrings,
}

impl Default for DScanTabState {
    fn default() -> Self {
        Self {
            raw_input: String::new(),
            last_analyzed_hash: hash_text(""),
            current: DScanAnalysis::default(),
            previous: None,
            last_diff: None,
            pending_eval_at: None,
            cached: CachedDScanStrings::default(),
        }
    }
}

/// Compute a fast non-cryptographic hash of a D-Scan input string.
fn hash_text(s: &str) -> u64 {
    let mut h = FxHasher::default();
    h.write_usize(s.len());
    h.write(s.as_bytes());
    h.finish()
}

/// Map a five-tier threat verdict to its `(foreground, background)` pill colors.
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

/// Format a list of `(ship_name, count)` diff entries into `out` with a prefix and sign.
fn format_diff_list(out: &mut String, prefix: &str, sign: char, entries: &[(String, usize)]) {
    if entries.is_empty() {
        return;
    }
    out.push_str(prefix);
    for (idx, (name, qty)) in entries.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        let _ = write!(out, "{}{} {}", sign, qty, name);
    }
}

/// Rebuild cached snapshot-diff strings from `state.last_diff`.
fn rebuild_diff_cache(state: &mut DScanTabState) {
    state.cached.diff_header.clear();
    state.cached.diff_added.clear();
    state.cached.diff_removed.clear();

    let Some(ref diff) = state.last_diff else {
        return;
    };
    let _ = write!(
        state.cached.diff_header,
        "Snapshot Diff vs Baseline (Δt {:.1}s):",
        diff.time_delta_sec
    );
    format_diff_list(&mut state.cached.diff_added, "ARRIVED: ", '+', &diff.added);
    format_diff_list(
        &mut state.cached.diff_removed,
        "DEPARTED: ",
        '-',
        &diff.removed,
    );
}

/// Rebuild all cached summary pills, class breakdown rows, and diff strings.
fn rebuild_analysis_cache(state: &mut DScanTabState) {
    let cur = &state.current;
    state.cached.total_hostiles_label = format!("Total Hostiles: {}", cur.total_ships);
    let rb = &cur.range_brackets;
    state.cached.brackets_label = format!(
        "Point <=20km: {} | Grid: {} | Off-Grid: {}",
        rb.point_le_20km, rb.grid_20_150km, rb.off_grid_gt_150km
    );
    state.cached.closest_label = if cur.closest_ship_au.is_some() {
        format!("Closest: {}", format_distance_au(cur.closest_ship_au))
    } else {
        String::new()
    };

    state.cached.tactical_pills.clear();
    for (obj, cnt) in &cur.tactical_objects {
        state
            .cached
            .tactical_pills
            .push(format!("⚠ {} x{}", obj, cnt));
    }

    state.cached.class_rows.clear();
    state.cached.copy_breakdown.clear();
    for (row_idx, cs) in cur.class_summaries.iter().enumerate() {
        let mut ships_str = String::new();
        for (idx, (n, q, _)) in cs.ships.iter().enumerate() {
            if idx > 0 {
                ships_str.push_str(", ");
            }
            if *q > 1 {
                let _ = write!(ships_str, "{} x{}", n, q);
            } else {
                ships_str.push_str(n);
            }
        }
        if row_idx > 0 {
            state.cached.copy_breakdown.push('\n');
        }
        let _ = write!(
            state.cached.copy_breakdown,
            "{} : {} : {}",
            cs.ship_class, cs.total_count, ships_str
        );
        state.cached.class_rows.push(CachedDScanRow {
            ship_class: cs.ship_class.clone(),
            threat_classification: cs.threat_classification.clone(),
            count_str: cs.total_count.to_string(),
            closest_str: format_distance_au(cs.closest_au),
            ships_str,
        });
    }

    rebuild_diff_cache(state);
}

/// Parse `state.raw_input`, compute any snapshot diff, and refresh cached strings.
fn run_dscan_analysis(state: &mut DScanTabState) {
    let new_hash = hash_text(&state.raw_input);
    let new_scan = parse_dscan(&state.raw_input);
    if let Some(ref prev) = state.previous {
        state.last_diff = Some(diff_snapshots(prev, &new_scan));
    } else if state.current.total_ships > 0 && new_hash != state.last_analyzed_hash {
        state.last_diff = Some(diff_snapshots(&state.current, &new_scan));
    }
    state.last_analyzed_hash = new_hash;
    state.current = new_scan;
    state.pending_eval_at = None;
    rebuild_analysis_cache(state);
}

/// Advance the debounce timer or populate initial cached labels on first frame.
fn poll_pending_analysis(ui: &egui::Ui, state: &mut DScanTabState) {
    if let Some(deadline) = state.pending_eval_at {
        if Instant::now() >= deadline {
            run_dscan_analysis(state);
        } else {
            ui.ctx()
                .request_repaint_after(Duration::from_millis(DSCAN_REPAINT_MS));
        }
    } else if state.cached.total_hostiles_label.is_empty() {
        rebuild_analysis_cache(state);
    }
}

/// Render the action buttons beneath the D-Scan text editor.
fn render_input_toolbar(ui: &mut egui::Ui, state: &mut DScanTabState, bus: &EventBus) {
    ui.horizontal_wrapped(|ui| {
        if ui.add(theme::slate_button("📋 Paste Clipboard")).clicked()
            && let Some(clip) = read_system_clipboard_text()
        {
            state.raw_input = clip;
            run_dscan_analysis(state);
        }
        if ui.add(theme::slate_button("Clear")).clicked() {
            state.raw_input.clear();
            state.last_analyzed_hash = hash_text("");
            state.current = DScanAnalysis::default();
            state.previous = None;
            state.last_diff = None;
            state.pending_eval_at = None;
            rebuild_analysis_cache(state);
        }
        if ui
            .add(theme::slate_button("Save Snapshot Baseline"))
            .clicked()
        {
            if state.pending_eval_at.is_some() {
                run_dscan_analysis(state);
            }
            state.previous = Some(state.current.clone());
            state.last_diff = None;
            rebuild_diff_cache(state);
        }
        if state.current.total_ships > 0
            && ui
                .add(theme::slate_button("Send to Hostile Comp ->"))
                .clicked()
        {
            bus.publish(AppEvent::SendDScanToHostileComp {
                raw_text: state.raw_input.clone(),
            });
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(theme::crimson_button("⚡ Analyze D-Scan")).clicked()
                && (state.pending_eval_at.is_some()
                    || hash_text(&state.raw_input) != state.last_analyzed_hash)
            {
                run_dscan_analysis(state);
            }
        });
    });
}

/// Render the top card containing the D-Scan input box and action toolbar.
fn render_input_card(ui: &mut egui::Ui, state: &mut DScanTabState, bus: &EventBus) {
    theme::card_frame().show(ui, |ui| {
        ui.label(
            RichText::new("Directional Scan Input (Paste from EVE D-Scan window, or comma/free-text list)")
                .color(theme::BONE_IVORY)
                .small()
                .strong(),
        );
        let resp = theme::bounded_editor(
ui,
"directional_scan",
6,
ui.available_width(),
egui::TextEdit::multiline(&mut state.raw_input)
                .code_editor()
                .hint_text(theme::placeholder("Paste raw Directional Scan clipboard rows, '5x Sabre, 3x Muninn', or '8 Muninn'...")),
);
        if resp.changed() {
            state.pending_eval_at =
                Some(Instant::now() + Duration::from_millis(DSCAN_DEBOUNCE_MS));
            ui.ctx()
                .request_repaint_after(Duration::from_millis(DSCAN_REPAINT_MS));
        }
        ui.add_space(4.0);
        render_input_toolbar(ui, state, bus);
    });
}

/// Render the threat verdict, hostile count, range brackets, and tactical object pills.
fn render_threat_banner(ui: &mut egui::Ui, state: &DScanTabState) {
    ui.horizontal_wrapped(|ui| {
        let (v_fg, v_bg) = verdict_colors(state.current.threat_verdict);
        theme::status_pill(ui, state.current.threat_verdict.label(), v_fg, v_bg, v_fg);
        theme::status_pill(
            ui,
            &state.cached.total_hostiles_label,
            theme::BONE_WHITE,
            theme::VOID_PANEL,
            theme::GRAPHITE_LIGHT,
        );
        if state.current.total_ships > 0 {
            theme::status_pill(
                ui,
                &state.cached.brackets_label,
                theme::HUD_CYAN,
                theme::VOID_PANEL,
                theme::GRAPHITE_LIGHT,
            );
            if !state.cached.closest_label.is_empty() {
                theme::status_pill(
                    ui,
                    &state.cached.closest_label,
                    theme::HUD_AMBER,
                    theme::VOID_PANEL,
                    theme::GRAPHITE_LIGHT,
                );
            }
        }
        for pill in &state.cached.tactical_pills {
            theme::status_pill(
                ui,
                pill,
                theme::HUD_AMBER,
                theme::CARTEL_CRIMSON_DIM,
                theme::HUD_AMBER,
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(theme::slate_button("Copy Breakdown")).clicked() {
                ui.ctx().copy_text(state.cached.copy_breakdown.clone());
            }
        });
    });
}

/// Render the striped ship-class breakdown matrix grid.
fn render_breakdown_table(ui: &mut egui::Ui, state: &DScanTabState) {
    egui::Grid::new("dscan_matrix_grid")
        .striped(true)
        .min_col_width(82.0)
        .show(ui, |ui| {
            for column in [
                "Ship Class / Category",
                "Threat",
                "Count",
                "Closest",
                "Vessel Breakdown (Types & Quantities)",
            ] {
                ui.label(RichText::new(column).color(theme::COPPER).strong());
            }
            ui.end_row();
            for row in &state.cached.class_rows {
                ui.label(
                    RichText::new(&row.ship_class)
                        .color(theme::HUD_AMBER)
                        .strong(),
                );
                ui.label(
                    RichText::new(&row.threat_classification)
                        .color(theme::CARTEL_ALERT)
                        .small(),
                );
                ui.label(
                    RichText::new(&row.count_str)
                        .color(theme::BONE_WHITE)
                        .strong(),
                );
                ui.label(RichText::new(&row.closest_str).color(theme::HUD_CYAN));
                ui.label(RichText::new(&row.ships_str).color(theme::BONE_IVORY));
                ui.end_row();
            }
        });
}

/// Render the snapshot diff section below the breakdown table when a diff is available.
fn render_snapshot_diff(ui: &mut egui::Ui, state: &DScanTabState) {
    let Some(ref diff) = state.last_diff else {
        return;
    };
    ui.add_space(10.0);
    ui.separator();
    ui.label(
        RichText::new(&state.cached.diff_header)
            .color(theme::HUD_CYAN)
            .strong(),
    );
    if diff.added.is_empty() && diff.removed.is_empty() {
        ui.label(RichText::new("Δ Grid Stable (No Changes)").color(theme::STATUS_ONLINE));
    } else {
        if !state.cached.diff_added.is_empty() {
            ui.label(RichText::new(&state.cached.diff_added).color(theme::CARTEL_ALERT));
        }
        if !state.cached.diff_removed.is_empty() {
            ui.label(RichText::new(&state.cached.diff_removed).color(theme::STATUS_ONLINE));
        }
    }
}

/// Render the bottom card containing the threat banner, breakdown matrix, and snapshot diff.
fn render_analysis_card(ui: &mut egui::Ui, state: &DScanTabState) {
    theme::card_frame().show(ui, |ui| {
        render_threat_banner(ui, state);
        ui.add_space(4.0);
        let table_h = (ui.available_height() - 10.0).max(160.0);
        theme::well_frame().show(ui, |ui| {
            ui.set_min_size(egui::vec2(ui.available_width(), table_h));
            if state.raw_input.trim().is_empty()
                && state.cached.class_rows.is_empty()
                && state.last_diff.is_none()
            {
                crate::ui::instruments::standby(ui, table_h, 2);
            }
            ScrollArea::both()
                .id_salt("dscan_table_scroll")
                .max_height(table_h)
                .show(ui, |ui| {
                    render_breakdown_table(ui, state);
                    render_snapshot_diff(ui, state);
                });
        });
    });
}

/// Render Tab 3 (Directional Scanner Analyzer).
pub fn show(ui: &mut egui::Ui, state: &mut DScanTabState, bus: &EventBus) {
    poll_pending_analysis(ui, state);
    theme::tab_kicker(ui, "D-SCAN");
    render_input_card(ui, state, bus);
    render_analysis_card(ui, state);
}
