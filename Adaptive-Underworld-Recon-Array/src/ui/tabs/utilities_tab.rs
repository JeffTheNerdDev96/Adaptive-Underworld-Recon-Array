// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================

//! Tab 7: Industrial & Tactical Utilities Multi-Suite (all 6 sub-tabs:
//! Cargo & Loot Valuation, Reprocessing & Refining, Survey Scan & Mining Ledger,
//! Killmail Importer & EFT, Planetary Industry, and Offline SDE Market Index).

use crate::core::eve_data::eve_data;
use crate::core::events::{AppEvent, EventBus};
use crate::core::fast_hash::FxHashSet;
use crate::subsystems::combat::{CombatService, MiningLedgerSummary};
use crate::subsystems::utilities::{
    KillmailReport, PiCalculation, ReprocessingReport, SurveyScanReport, ValuationReport,
    appraise_cargo_with_options, calculate_pi, calculate_reprocessing, list_pi_commodities_slice,
    parse_killmail, parse_survey_scan,
};
use crate::ui::theme;
use egui::{RichText, ScrollArea};
use std::time::{Duration, Instant};

/// Debounce interval before re-parsing typed clipboard inputs.
const DEBOUNCE_DELAY: Duration = Duration::from_millis(150);

/// Active sub-tab within the Utilities multi-suite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UtilSubTab {
    /// Cargo hold, inventory, and loot appraisal.
    Valuation,
    /// Ore reprocessing and mineral yield calculator.
    Reprocessing,
    /// Asteroid survey scanner planner and live gamelog mining ledger.
    SurveyMining,
    /// EVE/zKillboard killmail parser and EFT exporter.
    Killmail,
    /// Planetary Industry (PI) BOM and POCO tax calculator.
    PlanetaryIndustry,
    /// Searchable offline SDE baseline price index.
    MarketIndex,
}

/// Persistent UI state for all six Utilities sub-tabs.
pub struct UtilitiesTabState {
    /// Currently selected Utilities sub-tab.
    pub active_sub: UtilSubTab,
    /// Raw clipboard input for cargo/loot appraisal.
    pub cargo_input: String,
    /// Whether to estimate prices for unpriced items using tier fallbacks.
    pub use_tier_fallback: bool,
    /// Most recent cargo valuation report.
    pub valuation: ValuationReport,
    /// Selected or typed ore name for reprocessing.
    pub ore_name: String,
    /// Quantity of ore units to reprocess.
    pub ore_units: u64,
    /// Effective refining yield percentage (`0.0..=100.0`).
    pub yield_pct: f64,
    /// Station/structure refining tax percentage (`0.0..=50.0`).
    pub tax_pct: f64,
    /// Most recent reprocessing calculation result, if the ore matched.
    pub reproc_report: Option<ReprocessingReport>,
    /// Raw EVE survey scanner clipboard input.
    pub survey_input: String,
    /// Mining laser yield in m³ per cycle.
    pub laser_m3: f64,
    /// Mining laser cycle duration in seconds.
    pub cycle_sec: f64,
    /// Number of active mining lasers/strip miners.
    pub laser_count: usize,
    /// Most recent parsed survey scanner depletion report.
    pub survey_report: SurveyScanReport,
    /// Raw EVE/zKillboard killmail clipboard input.
    pub km_input: String,
    /// Most recent parsed killmail report and EFT export.
    pub km_report: KillmailReport,
    /// Selected Planetary Industry target commodity name.
    pub pi_commodity: String,
    /// Desired daily PI output units.
    pub pi_units: u64,
    /// Customs Office (POCO) tax percentage.
    pub poco_tax: f64,
    /// Most recent Planetary Industry demand and tax calculation.
    pub pi_calc: PiCalculation,
    /// Search query string for the offline SDE price index.
    pub market_search: String,
    /// Tracks whether one-time default PI and reprocessing calculations have run.
    initialized: bool,
    /// Timestamp of the last unparsed cargo input keystroke for debouncing.
    val_dirty_since: Option<Instant>,
    /// Timestamp of the last unparsed killmail input keystroke for debouncing.
    km_dirty_since: Option<Instant>,
    /// Last query string used to populate `cached_market_rows`.
    cached_market_query: Option<String>,
    /// Cached `(item_name, baseline_isk, category_label)` rows for the price index.
    cached_market_rows: Vec<(&'static str, f64, &'static str)>,
}

impl Default for UtilitiesTabState {
    fn default() -> Self {
        Self {
            active_sub: UtilSubTab::Valuation,
            cargo_input: String::new(),
            use_tier_fallback: false,
            valuation: ValuationReport::default(),
            ore_name: "Concentrated Veldspar".to_string(),
            ore_units: 10_000,
            yield_pct: 78.5,
            tax_pct: 2.0,
            reproc_report: None,
            survey_input: String::new(),
            laser_m3: 1500.0,
            cycle_sec: 180.0,
            laser_count: 2,
            survey_report: SurveyScanReport::default(),
            km_input: String::new(),
            km_report: KillmailReport::default(),
            pi_commodity: String::new(),
            pi_units: 1000,
            poco_tax: 10.0,
            pi_calc: PiCalculation::default(),
            market_search: String::new(),
            initialized: false,
            val_dirty_since: None,
            km_dirty_since: None,
            cached_market_query: None,
            cached_market_rows: Vec::new(),
        }
    }
}

impl UtilitiesTabState {
    /// Lazily initializes default PI and reprocessing calculations on first render.
    fn ensure_initialized(&mut self) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        let first_pi = list_pi_commodities_slice()
            .first()
            .map(|(n, _)| n.clone())
            .unwrap_or_else(|| "Water".to_string());
        self.pi_commodity = first_pi;
        self.pi_calc = calculate_pi(&self.pi_commodity, self.pi_units, self.poco_tax);
        self.reproc_report =
            calculate_reprocessing(&self.ore_name, self.ore_units, self.yield_pct, self.tax_pct);
    }

    /// Rebuilds the sorted offline SDE price index cache when `market_search` changes.
    fn ensure_market_rows_cached(&mut self) {
        if self.cached_market_query.as_deref() == Some(self.market_search.as_str()) {
            return;
        }
        self.cached_market_query = Some(self.market_search.clone());
        let q = self.market_search.trim().to_ascii_lowercase();
        let market = &eve_data().market;

        self.cached_market_rows.clear();
        let mut seen: FxHashSet<String> = FxHashSet::default();
        for (name, &price) in &market.mineral_prices {
            if (q.is_empty()
                || name.to_ascii_lowercase().contains(&q)
                || "refined mineral".contains(&q))
                && seen.insert(name.to_ascii_lowercase())
            {
                self.cached_market_rows
                    .push((name.as_str(), price, "Refined Mineral"));
            }
        }
        for (name, &price) in &market.baseline_item_prices {
            if (q.is_empty()
                || name.to_ascii_lowercase().contains(&q)
                || "standard market".contains(&q))
                && seen.insert(name.to_ascii_lowercase())
            {
                self.cached_market_rows
                    .push((name.as_str(), price, "Standard Market"));
            }
        }
        if !q.is_empty() {
            for (name, &price) in eve_data().item_price_snapshot() {
                let lower = name.to_ascii_lowercase();
                if seen.contains(&lower) {
                    continue;
                }
                if lower.contains(&q) || "market snapshot".contains(&q) {
                    seen.insert(lower);
                    self.cached_market_rows
                        .push((name.as_str(), price, "Market Snapshot"));
                }
            }
        }
        self.cached_market_rows.sort_by(|a, b| a.0.cmp(b.0));
    }
}

/// Returns `true` if a clipboard paste event occurred during this `egui` frame.
fn had_paste_event(ui: &egui::Ui) -> bool {
    ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))))
}

/// Tracks debounced text edits, returning `true` when an immediate paste or elapsed debounce
/// should trigger a re-parse.
fn poll_debounced_edit(ui: &egui::Ui, changed: bool, dirty_since: &mut Option<Instant>) -> bool {
    if changed {
        if had_paste_event(ui) {
            *dirty_since = None;
            return true;
        }
        *dirty_since = Some(Instant::now());
        ui.ctx()
            .request_repaint_after(DEBOUNCE_DELAY + Duration::from_millis(5));
        return false;
    }

    if let Some(since) = *dirty_since {
        if since.elapsed() >= DEBOUNCE_DELAY {
            *dirty_since = None;
            return true;
        }
        ui.ctx().request_repaint_after(
            DEBOUNCE_DELAY.saturating_sub(since.elapsed()) + Duration::from_millis(5),
        );
    }
    false
}

/// Renders the Utilities tab, including its 6 sub-tab selectors and active sub-tab body.
pub fn show(
    ui: &mut egui::Ui,
    state: &mut UtilitiesTabState,
    combat: &mut CombatService,
    bus: &EventBus,
) {
    state.ensure_initialized();
    show_subtab_bar(ui, state);

    theme::card_frame().show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        match state.active_sub {
            UtilSubTab::Valuation => show_valuation(ui, state),
            UtilSubTab::Reprocessing => show_reprocessing(ui, state),
            UtilSubTab::SurveyMining => show_survey(ui, state, combat),
            UtilSubTab::Killmail => show_killmail(ui, state, bus),
            UtilSubTab::PlanetaryIndustry => show_pi(ui, state),
            UtilSubTab::MarketIndex => show_market_index(ui, state),
        }
    });
}

/// Renders the horizontal sub-tab selector strip for the Utilities suite.
fn show_subtab_bar(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
    let subtabs = [
        (UtilSubTab::Valuation, "Cargo & Loot Valuation"),
        (UtilSubTab::Reprocessing, "Reprocessing & Refining"),
        (UtilSubTab::SurveyMining, "Survey Scan & Mining Ledger"),
        (UtilSubTab::Killmail, "Killmail Importer & EFT"),
        (UtilSubTab::PlanetaryIndustry, "Planetary Industry (PI)"),
        (UtilSubTab::MarketIndex, "Item & Price Index"),
    ];

    crate::ui::instruments::tab_row(
        ui,
        subtabs,
        &mut state.active_sub,
        ["Cargo", "Refining", "Mining", "Killmail", "PI", "Prices"],
        true,
    );
}

/// Renders the Cargo & Loot Valuation sub-tab.
fn show_valuation(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
    show_valuation_input(ui, state);
    show_valuation_toolbar(ui, state);
    show_valuation_table(ui, &state.valuation);
}

/// Renders the cargo clipboard input box with paste-immediate / typed-debounced appraisal.
fn show_valuation_input(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
    theme::readout(ui, "Paste EVE Inventory, Cargo Hold, or Loot Clipboard");
    let r = theme::bounded_editor(
        ui,
        "utilities_paste_0",
        7,
        ui.available_width(),
        egui::TextEdit::multiline(&mut state.cargo_input)
            .code_editor()
            .hint_text(theme::placeholder(
                "Paste tab-separated inventory rows, '100x Tritanium', or '10 Sabre'...",
            )),
    );
    if poll_debounced_edit(ui, r.changed(), &mut state.val_dirty_since) {
        state.valuation = appraise_cargo_with_options(&state.cargo_input, state.use_tier_fallback);
    }
}

/// Renders the Appraise/Clear controls, tier-fallback toggle, and total ISK/volume summary.
fn show_valuation_toolbar(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
    ui.horizontal_wrapped(|ui| {
        if ui.add(theme::crimson_button("Appraise Cargo")).clicked() {
            state.val_dirty_since = None;
            state.valuation =
                appraise_cargo_with_options(&state.cargo_input, state.use_tier_fallback);
        }
        if ui.add(theme::slate_button("Clear")).clicked() {
            state.cargo_input.clear();
            state.val_dirty_since = None;
            state.valuation = ValuationReport::default();
        }
        if ui
            .checkbox(&mut state.use_tier_fallback, "Estimate Unknown Tiers")
            .changed()
        {
            state.val_dirty_since = None;
            state.valuation =
                appraise_cargo_with_options(&state.cargo_input, state.use_tier_fallback);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            theme::well_frame().show(ui, |ui| {
                ui.label(
                    RichText::new(format!(
                        "Total: {} | Volume: {:.1} m³ | Hauler: {}",
                        theme::format_isk(state.valuation.total_isk),
                        state.valuation.total_m3,
                        if state.valuation.items.is_empty() {
                            "None"
                        } else {
                            &state.valuation.recommended_hauler
                        }
                    ))
                    .color(theme::HUD_AMBER)
                    .small()
                    .strong(),
                );
            });
        });
    });
}

/// Renders the virtualized cargo valuation table inside a sunken well frame.
fn show_valuation_table(ui: &mut egui::Ui, valuation: &ValuationReport) {
    let tbl_h = (ui.available_height() - 8.0).max(160.0);
    theme::well_frame().show(ui, |ui| {
        let avail_w = ui.available_width();
        ui.set_min_size(egui::vec2(avail_w, tbl_h));
        let cols = valuation_column_widths(avail_w);

        ui.horizontal(|ui| {
            let headers = [
                "Item Name",
                "Category",
                "Quantity",
                "Unit Price (ISK)",
                "Total ISK",
                "Volume (m³)",
            ];
            for (w, title) in cols.iter().zip(headers) {
                ui.add_sized(
                    [*w, 18.0],
                    egui::Label::new(RichText::new(title).color(theme::COPPER).strong().small()),
                );
            }
        });
        ui.separator();

        let body_h = (tbl_h - 28.0).max(110.0);
        let row_h = 20.0;
        ScrollArea::vertical()
            .id_salt("val_items")
            .max_height(body_h)
            .show_rows(ui, row_h, valuation.items.len(), |ui, range| {
                for idx in range {
                    show_valuation_row(ui, valuation, idx, &cols, row_h);
                }
            });
    });
}

/// Computes responsive column widths for the 6-column cargo valuation table.
fn valuation_column_widths(avail_w: f32) -> [f32; 6] {
    let c_name = (avail_w * 0.30).max(110.0);
    let c_cat = (avail_w * 0.16).max(80.0);
    let c_qty = (avail_w * 0.11).max(60.0);
    let c_unit = (avail_w * 0.15).max(76.0);
    let c_tot = (avail_w * 0.16).max(80.0);
    let c_vol = (avail_w - c_name - c_cat - c_qty - c_unit - c_tot - 28.0).max(64.0);
    [c_name, c_cat, c_qty, c_unit, c_tot, c_vol]
}

/// Renders a single appraised item row in the cargo valuation table.
fn show_valuation_row(
    ui: &mut egui::Ui,
    valuation: &ValuationReport,
    idx: usize,
    cols: &[f32; 6],
    row_h: f32,
) {
    let Some(it) = valuation.items.get(idx) else {
        return;
    };
    ui.horizontal(|ui| {
        ui.add_sized([cols[0], row_h], egui::Label::new(&it.name).truncate());
        ui.add_sized(
            [cols[1], row_h],
            egui::Label::new(RichText::new(&it.category).color(theme::BONE_MUTED).small())
                .truncate(),
        );
        ui.add_sized(
            [cols[2], row_h],
            egui::Label::new(it.quantity.to_string()).truncate(),
        );
        ui.add_sized(
            [cols[3], row_h],
            egui::Label::new(if it.priced {
                theme::format_isk(it.unit_price_isk)
            } else {
                "—".to_string()
            })
            .truncate(),
        );
        ui.add_sized(
            [cols[4], row_h],
            egui::Label::new(if it.priced {
                theme::format_isk(it.total_isk)
            } else {
                "Unpriced".to_string()
            })
            .truncate(),
        );
        ui.add_sized(
            [cols[5], row_h],
            egui::Label::new(format!("{:.1}", it.total_m3)).truncate(),
        );
    });
}

/// Renders the Reprocessing & Refining sub-tab.
fn show_reprocessing(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
    theme::readout(ui, "ORE REPROCESSING");
    show_reprocessing_controls(ui, state);
    show_reprocessing_results(ui, state.reproc_report.as_ref());
}

/// Renders the ore selector, unit/yield/tax inputs, and Calculate trigger.
fn show_reprocessing_controls(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
    let all_ores = eve_data().all_ore_names_sorted_slice();
    let mut changed = false;

    ui.horizontal_wrapped(|ui| {
        ui.label("Ore:");
        egui::ComboBox::from_id_salt("reproc_ore_combo")
            .selected_text(&state.ore_name)
            .width(210.0)
            .show_ui(ui, |ui| {
                for ore in all_ores {
                    if ui.selectable_label(state.ore_name == *ore, ore).clicked() {
                        state.ore_name = ore.clone();
                        changed = true;
                    }
                }
            });
        let r1 = ui.add(
            egui::TextEdit::singleline(&mut state.ore_name)
                .desired_width(155.0)
                .hint_text(theme::placeholder("or type Compressed...")),
        );
        ui.label("Units:");
        let r2 = ui.add(egui::DragValue::new(&mut state.ore_units).speed(100));
        ui.label("Yield %:");
        let r3 = ui.add(
            egui::DragValue::new(&mut state.yield_pct)
                .range(0.0..=100.0)
                .speed(0.5),
        );
        ui.label("Tax %:");
        let r4 = ui.add(
            egui::DragValue::new(&mut state.tax_pct)
                .range(0.0..=50.0)
                .speed(0.25),
        );
        if ui.add(theme::crimson_button("Calculate")).clicked()
            || changed
            || r1.changed()
            || r2.changed()
            || r3.changed()
            || r4.changed()
        {
            state.reproc_report = calculate_reprocessing(
                &state.ore_name,
                state.ore_units,
                state.yield_pct,
                state.tax_pct,
            );
        }
    });
}

/// Renders the reprocessing summary banner, refine-vs-sell margin, and mineral yield table.
fn show_reprocessing_results(ui: &mut egui::Ui, report: Option<&ReprocessingReport>) {
    let Some(rep) = report else {
        ui.label(RichText::new("Ore not found in offline SDE table.").color(theme::CARTEL_ALERT));
        return;
    };

    ui.label(
        RichText::new(format!(
            "Matched: {} ({} batches) — Net Refined: {} (Gross: {} | Tax: -{})",
            rep.ore_matched,
            rep.batches,
            theme::format_isk(rep.net_isk),
            theme::format_isk(rep.gross_isk),
            theme::format_isk(rep.tax_isk),
        ))
        .color(theme::STATUS_ONLINE)
        .strong(),
    );

    if rep.raw_ore_value_isk > 0.0 {
        show_reprocessing_profit_line(ui, rep);
    }

    show_reprocessing_mineral_grid(ui, rep);
}

/// Renders the raw-ore versus refined-mineral net gain comparison line.
fn show_reprocessing_profit_line(ui: &mut egui::Ui, rep: &ReprocessingReport) {
    let gain_col = if rep.net_gain_isk >= 0.0 {
        theme::STATUS_ONLINE
    } else {
        theme::CARTEL_ALERT
    };
    let net_gain_rounded = if rep.net_gain_isk.is_finite() {
        rep.net_gain_isk.round() as i64
    } else {
        0
    };
    let margin = if rep.profit_margin_pct.is_finite() {
        rep.profit_margin_pct
    } else {
        0.0
    };
    ui.label(
        RichText::new(format!(
            "Raw Ore Value: {}  |  Refine vs Sell Net Gain: {:+} ISK ({:+.1}%)",
            theme::format_isk(rep.raw_ore_value_isk),
            net_gain_rounded,
            margin
        ))
        .color(gain_col)
        .strong()
        .small(),
    );
}

/// Renders the striped mineral output grid for a reprocessing report.
fn show_reprocessing_mineral_grid(ui: &mut egui::Ui, rep: &ReprocessingReport) {
    theme::well_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::Grid::new("reproc_grid")
            .striped(true)
            .min_col_width(120.0)
            .show(ui, |ui| {
                ui.label(RichText::new("Mineral").color(theme::COPPER).strong());
                ui.label(RichText::new("Yield Qty").color(theme::COPPER).strong());
                ui.label(
                    RichText::new("Unit Price (ISK)")
                        .color(theme::COPPER)
                        .strong(),
                );
                ui.label(RichText::new("Est. ISK").color(theme::COPPER).strong());
                ui.end_row();
                for (m, q, isk) in &rep.minerals {
                    let up = rep.mineral_unit_prices.get(m).copied().unwrap_or(0.0);
                    ui.label(m);
                    ui.label(q.to_string());
                    ui.label(theme::format_isk(up));
                    ui.label(theme::format_isk(*isk));
                    ui.end_row();
                }
            });
    });
}

/// Renders the Survey Scan & Mining Ledger two-column sub-tab.
fn show_survey(ui: &mut egui::Ui, state: &mut UtilitiesTabState, combat: &mut CombatService) {
    ui.columns(2, |cols| {
        show_survey_scanner_panel(&mut cols[0], state);
        show_mining_ledger_panel(&mut cols[1], combat);
    });
}

/// Renders the left-hand Survey Scanner Depletion Planner controls, input, and rock table.
fn show_survey_scanner_panel(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
    theme::readout(ui, "SURVEY SCANNER DEPLETION PLANNER");
    ui.horizontal_wrapped(|ui| {
        ui.label("m³/Cycle:");
        ui.add(egui::DragValue::new(&mut state.laser_m3).range(10.0..=20000.0));
        ui.label("Cycle (s):");
        ui.add(egui::DragValue::new(&mut state.cycle_sec).range(5.0..=600.0));
        ui.label("Lasers:");
        ui.add(egui::DragValue::new(&mut state.laser_count).range(1..=10));
        if ui.add(theme::crimson_button("Analyze Survey")).clicked() {
            state.survey_report = parse_survey_scan(
                &state.survey_input,
                state.laser_m3,
                state.cycle_sec,
                state.laser_count,
            );
        }
    });
    theme::bounded_editor(
        ui,
        "utilities_paste_1",
        5,
        ui.available_width(),
        egui::TextEdit::multiline(&mut state.survey_input)
            .code_editor()
            .hint_text(theme::placeholder(
                "Paste EVE Survey Scanner results (Ore\\tQty\\tVolume m3\\tDistance)...",
            )),
    );
    ui.label(
        RichText::new(format!(
            "Total: {:.1} m³  |  {:.0} m³/hr  |  Clear: {}",
            state.survey_report.total_m3,
            state.survey_report.m3_per_hour,
            if state.survey_report.clear_time_formatted.is_empty() {
                "0m 0s"
            } else {
                &state.survey_report.clear_time_formatted
            }
        ))
        .color(theme::HUD_AMBER)
        .strong()
        .small(),
    );
    show_survey_rocks_table(ui, &state.survey_report);
}

/// Renders the virtualized asteroid rocks table for the parsed survey scan.
fn show_survey_rocks_table(ui: &mut egui::Ui, report: &SurveyScanReport) {
    theme::well_frame().show(ui, |ui| {
        let avail_w = ui.available_width();
        let avail_h = (ui.available_height() - 10.0).max(120.0);
        ui.set_min_size(egui::vec2(avail_w, avail_h));
        let c_ore = (avail_w * 0.30).max(80.0);
        let c_units = (avail_w * 0.18).max(56.0);
        let c_m3 = (avail_w * 0.17).max(52.0);
        let c_cyc = (avail_w * 0.15).max(46.0);
        let c_dist = (avail_w - c_ore - c_units - c_m3 - c_cyc - 24.0).max(54.0);

        ui.horizontal(|ui| {
            for (w, title) in [
                (c_ore, "Ore"),
                (c_units, "Units"),
                (c_m3, "m³"),
                (c_cyc, "Cycles"),
                (c_dist, "Dist"),
            ] {
                ui.add_sized(
                    [w, 18.0],
                    egui::Label::new(RichText::new(title).color(theme::COPPER).strong().small()),
                );
            }
        });
        ui.separator();

        let body_h = (avail_h - 28.0).max(80.0);
        let row_h = 20.0;
        ScrollArea::vertical()
            .id_salt("survey_rocks")
            .max_height(body_h)
            .show_rows(ui, row_h, report.rocks.len(), |ui, range| {
                for idx in range {
                    let Some(r) = report.rocks.get(idx) else {
                        continue;
                    };
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [c_ore, row_h],
                            egui::Label::new(RichText::new(&r.ore_name).small()).truncate(),
                        );
                        ui.add_sized(
                            [c_units, row_h],
                            egui::Label::new(RichText::new(r.units.to_string()).small()).truncate(),
                        );
                        ui.add_sized(
                            [c_m3, row_h],
                            egui::Label::new(RichText::new(format!("{:.1}", r.volume_m3)).small())
                                .truncate(),
                        );
                        ui.add_sized(
                            [c_cyc, row_h],
                            egui::Label::new(RichText::new(r.cycles_ceil.to_string()).small())
                                .truncate(),
                        );
                        ui.add_sized(
                            [c_dist, row_h],
                            egui::Label::new(RichText::new(&r.distance).small()).truncate(),
                        );
                    });
                }
            });
    });
}

/// Renders the right-hand Live Gamelog Mining Ledger header, KPI pills, and ore breakdown.
fn show_mining_ledger_panel(ui: &mut egui::Ui, combat: &mut CombatService) {
    let ledger = combat.mining_ledger_summary();
    ui.horizontal(|ui| {
        theme::readout(ui, "LIVE GAMELOG MINING LEDGER");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(theme::slate_button("Reset Ledger")).clicked() {
                combat.clear_mining_ledger();
            }
        });
    });
    ui.horizontal_wrapped(|ui| {
        theme::status_pill(
            ui,
            &format!("Mined: {:.1} m³", ledger.total_m3),
            theme::HUD_CYAN,
            theme::VOID_PANEL,
            theme::GRAPHITE_LIGHT,
        );
        theme::status_pill(
            ui,
            &format!("Est: {}", theme::format_isk(ledger.total_isk)),
            theme::STATUS_ONLINE,
            theme::VOID_PANEL,
            theme::GRAPHITE_LIGHT,
        );
        theme::status_pill(
            ui,
            &format!(
                "{:.0} m³/hr  |  {}/hr",
                ledger.m3_per_hour,
                theme::format_isk(ledger.isk_per_hour)
            ),
            theme::HUD_AMBER,
            theme::VOID_PANEL,
            theme::GRAPHITE_LIGHT,
        );
    });
    show_mining_ledger_table(ui, &ledger);
}

/// Renders the virtualized per-ore mining ledger table or an empty-state hint.
fn show_mining_ledger_table(ui: &mut egui::Ui, ledger: &MiningLedgerSummary) {
    theme::well_frame().show(ui, |ui| {
        let avail_w = ui.available_width();
        let avail_h = (ui.available_height() - 10.0).max(160.0);
        ui.set_min_size(egui::vec2(avail_w, avail_h));
        if ledger.by_ore.is_empty() {
            ui.label(
                RichText::new("No live mining cycles recorded yet. Enable Combat/Gamelog watching to track real-time ore yields.")
                    .color(theme::BONE_MUTED)
                    .italics()
                    .small(),
            );
            return;
        }

        let c_ore = (avail_w * 0.28).max(80.0);
        let c_cyc = (avail_w * 0.14).max(46.0);
        let c_units = (avail_w * 0.18).max(58.0);
        let c_vol = (avail_w * 0.20).max(64.0);
        let c_isk = (avail_w - c_ore - c_cyc - c_units - c_vol - 24.0).max(66.0);

        ui.horizontal(|ui| {
            for (w, title) in [
                (c_ore, "Ore Type"),
                (c_cyc, "Cycles"),
                (c_units, "Units"),
                (c_vol, "Volume (m³)"),
                (c_isk, "Est. ISK"),
            ] {
                ui.add_sized(
                    [w, 18.0],
                    egui::Label::new(RichText::new(title).color(theme::COPPER).strong().small()),
                );
            }
        });
        ui.separator();

        let body_h = (avail_h - 28.0).max(100.0);
        let row_h = 20.0;
        ScrollArea::vertical()
            .id_salt("mining_ledger_scroll")
            .max_height(body_h)
            .show_rows(ui, row_h, ledger.by_ore.len(), |ui, range| {
                for idx in range {
                    let Some((ore, units, m3, isk, cycles)) = ledger.by_ore.get(idx) else {
                        continue;
                    };
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [c_ore, row_h],
                            egui::Label::new(RichText::new(ore).small()).truncate(),
                        );
                        ui.add_sized(
                            [c_cyc, row_h],
                            egui::Label::new(RichText::new(cycles.to_string()).small()).truncate(),
                        );
                        ui.add_sized(
                            [c_units, row_h],
                            egui::Label::new(RichText::new(units.to_string()).small()).truncate(),
                        );
                        ui.add_sized(
                            [c_vol, row_h],
                            egui::Label::new(RichText::new(format!("{:.1}", m3)).small())
                                .truncate(),
                        );
                        ui.add_sized(
                            [c_isk, row_h],
                            egui::Label::new(
                                RichText::new(theme::format_isk(*isk))
                                    .color(theme::STATUS_ONLINE)
                                    .small(),
                            )
                            .truncate(),
                        );
                    });
                }
            });
    });
}

/// Keep report metadata out of the two editors so long names cannot shift either pane.
fn show_killmail(ui: &mut egui::Ui, state: &mut UtilitiesTabState, bus: &EventBus) {
    let line = ui.text_style_height(&egui::TextStyle::Monospace);
    let rows = ((ui.available_height() - 122.) / line)
        .floor()
        .clamp(3., 32.);
    let height = rows * line + 8.;
    ui.columns(2, |cols| {
        let left = &mut cols[0];
        theme::readout(left, "KILLMAIL INPUT");
        let r = theme::editor_at_height(
            left,
            "utilities_paste_2",
            height,
            left.available_width(),
            egui::TextEdit::multiline(&mut state.km_input)
                .code_editor()
                .hint_text(theme::placeholder(
                    "Paste an EVE killmail or zKillboard report here",
                )),
        );
        let parse = left
            .horizontal(|ui| ui.add(theme::crimson_button("Parse Killmail")).clicked())
            .inner;
        if parse {
            state.km_dirty_since = None;
        }
        if parse || poll_debounced_edit(left, r.changed(), &mut state.km_dirty_since) {
            state.km_report = parse_killmail(&state.km_input);
        }

        let right = &mut cols[1];
        theme::readout(right, "EFT PREVIEW");
        let mut eft = state.km_report.eft_export.as_str();
        theme::editor_at_height(
            right,
            "utilities_paste_3",
            height,
            right.available_width(),
            egui::TextEdit::multiline(&mut eft)
                .code_editor()
                .background_color(theme::INPUT_WELL)
                .hint_text(theme::placeholder("The exported fit will appear here")),
        );
        right.horizontal_wrapped(|ui| {
            let ready = !eft.is_empty();
            if ui
                .add_enabled(ready, theme::slate_button("Copy EFT"))
                .clicked()
            {
                ui.ctx().copy_text(eft.to_owned());
            }
            if ui
                .add_enabled(ready, theme::crimson_button("Open in Fitting"))
                .clicked()
            {
                bus.publish(AppEvent::ImportEftToFitting {
                    eft_text: eft.to_owned(),
                });
            }
        });
    });
    let report = &state.km_report;
    let fields = [
        ("Victim", &report.victim),
        ("Ship", &report.ship_hull),
        ("System", &report.system),
        ("Value", &report.total_value_isk),
        ("Damage", &report.total_damage),
    ];
    if fields.iter().any(|(_, v)| !v.is_empty()) {
        theme::well_frame().show(ui, |ui| {
            ui.columns(fields.len(), |cols| {
                for (col, (name, value)) in cols.iter_mut().zip(fields) {
                    col.label(RichText::new(name).small().color(theme::COPPER));
                    let text = if value.is_empty() {
                        "-"
                    } else {
                        value.as_str()
                    };
                    col.add(egui::Label::new(text).truncate())
                        .on_hover_text(text);
                }
            });
        });
    }
}

/// Renders the Planetary Industry (PI) sub-tab.
fn show_pi(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
    theme::readout(ui, "PRODUCTION & CUSTOMS TAX");
    show_pi_controls(ui, state);
    show_pi_demands_table(ui, &state.pi_calc);
}

/// Renders the PI commodity selector, daily output units, and POCO tax inputs.
fn show_pi_controls(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
    let all_pi = list_pi_commodities_slice();
    ui.horizontal_wrapped(|ui| {
        ui.label("Commodity:");
        egui::ComboBox::from_id_salt("pi_combo")
            .selected_text(&state.pi_commodity)
            .show_ui(ui, |ui| {
                for (name, tier) in all_pi {
                    if ui
                        .selectable_label(
                            state.pi_commodity == *name,
                            format!("[{}] {}", tier, name),
                        )
                        .clicked()
                    {
                        state.pi_commodity = name.clone();
                        state.pi_calc =
                            calculate_pi(&state.pi_commodity, state.pi_units, state.poco_tax);
                    }
                }
            });
        ui.label("Daily Units:");
        let r1 = ui.add(egui::DragValue::new(&mut state.pi_units).speed(50));
        ui.label("POCO Tax %:");
        let r2 = ui.add(
            egui::DragValue::new(&mut state.poco_tax)
                .range(0.0..=50.0)
                .speed(0.5),
        );
        if r1.changed() || r2.changed() {
            state.pi_calc = calculate_pi(&state.pi_commodity, state.pi_units, state.poco_tax);
        }
    });
}

/// Renders the PI summary banner and virtualized intermediate/raw-P0 demand table.
fn show_pi_demands_table(ui: &mut egui::Ui, calc: &PiCalculation) {
    theme::well_frame().show(ui, |ui| {
        let avail_w = ui.available_width();
        ui.set_width(avail_w);
        ui.label(
            RichText::new(format!(
                "{} ({}) — Output Volume: {:.1} m³  |  Export Tax: {}  |  Import Tax: {}",
                calc.commodity,
                calc.tier,
                calc.total_m3,
                theme::format_isk(calc.poco_export_tax_isk),
                theme::format_isk(calc.poco_import_tax_isk)
            ))
            .size(13.0)
            .color(theme::HUD_AMBER)
            .strong(),
        );
        ui.separator();

        let cols = pi_column_widths(avail_w);
        ui.horizontal(|ui| {
            let headers = [
                "Commodity",
                "Tier",
                "Units / Product",
                "Daily Units Required",
                "Daily Volume (m³)",
            ];
            for (w, title) in cols.iter().zip(headers) {
                ui.add_sized(
                    [*w, 18.0],
                    egui::Label::new(RichText::new(title).color(theme::COPPER).strong().small()),
                );
            }
        });
        ui.separator();

        let tbl_h = (ui.available_height() - 16.0).max(160.0);
        let total_rows = calc.intermediate_demands.len() + calc.raw_p0_demands.len();
        let row_h = 20.0;
        ScrollArea::vertical()
            .id_salt("pi_demands_scroll")
            .max_height(tbl_h)
            .show_rows(ui, row_h, total_rows, |ui, range| {
                for idx in range {
                    show_pi_demand_row(ui, calc, idx, &cols, row_h);
                }
            });
    });
}

/// Computes responsive column widths for the 5-column PI demand table.
fn pi_column_widths(avail_w: f32) -> [f32; 5] {
    let c_comm = (avail_w * 0.30).max(110.0);
    let c_tier = (avail_w * 0.12).max(52.0);
    let c_per = (avail_w * 0.18).max(80.0);
    let c_daily = (avail_w * 0.20).max(90.0);
    let c_vol = (avail_w - c_comm - c_tier - c_per - c_daily - 24.0).max(80.0);
    [c_comm, c_tier, c_per, c_daily, c_vol]
}

/// Renders a single intermediate or raw-P0 commodity row in the PI demand table.
fn show_pi_demand_row(
    ui: &mut egui::Ui,
    calc: &PiCalculation,
    idx: usize,
    cols: &[f32; 5],
    row_h: f32,
) {
    let inter_len = calc.intermediate_demands.len();
    let row_opt = if idx < inter_len {
        calc.intermediate_demands.get(idx)
    } else {
        calc.raw_p0_demands.get(idx - inter_len)
    };
    let Some(row) = row_opt else {
        return;
    };
    ui.horizontal(|ui| {
        ui.add_sized(
            [cols[0], row_h],
            egui::Label::new(&row.commodity).truncate(),
        );
        ui.add_sized(
            [cols[1], row_h],
            egui::Label::new(
                RichText::new(&row.tier)
                    .color(if row.tier == "P0" {
                        theme::HUD_CYAN
                    } else {
                        theme::HUD_AMBER
                    })
                    .strong(),
            )
            .truncate(),
        );
        ui.add_sized(
            [cols[2], row_h],
            egui::Label::new(format!("{:.1}", row.units_per_product)).truncate(),
        );
        ui.add_sized(
            [cols[3], row_h],
            egui::Label::new(row.daily_units_needed.to_string()).truncate(),
        );
        ui.add_sized(
            [cols[4], row_h],
            egui::Label::new(format!("{:.1}", row.daily_volume_m3)).truncate(),
        );
    });
}

/// Renders the searchable offline SDE Item & Price Index sub-tab.
fn show_market_index(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
    ui.horizontal(|ui| {
        theme::readout(
            ui,
            &format!(
                "OFFLINE PRICE INDEX  /  {} prices",
                eve_data().item_price_snapshot().len()
            ),
        );
        ui.add(
            egui::TextEdit::singleline(&mut state.market_search)
                .desired_width(260.0)
                .hint_text(theme::placeholder(
                    "Search item name, 'mineral', 'salvage'...",
                )),
        );
    });
    state.ensure_market_rows_cached();

    let h = (ui.available_height() - 10.0).max(160.0);
    theme::well_frame().show(ui, |ui| {
        let avail_w = ui.available_width();
        ui.set_min_size(egui::vec2(avail_w, h));
        let c_name = (avail_w * 0.48).max(160.0);
        let c_price = (avail_w * 0.26).max(100.0);
        let c_cat = (avail_w - c_name - c_price - 20.0).max(100.0);

        ui.horizontal(|ui| {
            ui.add_sized(
                [c_name, 18.0],
                egui::Label::new(
                    RichText::new("Item / Mineral")
                        .color(theme::COPPER)
                        .strong(),
                ),
            );
            ui.add_sized(
                [c_price, 18.0],
                egui::Label::new(RichText::new("Est. ISK").color(theme::COPPER).strong()),
            );
            ui.add_sized(
                [c_cat, 18.0],
                egui::Label::new(
                    RichText::new("Category / Type")
                        .color(theme::COPPER)
                        .strong(),
                ),
            );
        });
        ui.separator();

        let body_h = (h - 28.0).max(110.0);
        let row_h = 20.0;
        ScrollArea::vertical()
            .id_salt("market_idx_scroll")
            .max_height(body_h)
            .show_rows(ui, row_h, state.cached_market_rows.len(), |ui, range| {
                for idx in range {
                    let Some(&(name, price, cat)) = state.cached_market_rows.get(idx) else {
                        continue;
                    };
                    ui.horizontal(|ui| {
                        ui.add_sized([c_name, row_h], egui::Label::new(name).truncate());
                        ui.add_sized(
                            [c_price, row_h],
                            egui::Label::new(theme::format_isk(price)).truncate(),
                        );
                        ui.add_sized(
                            [c_cat, row_h],
                            egui::Label::new(RichText::new(cat).color(theme::BONE_MUTED).small())
                                .truncate(),
                        );
                    });
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn market_index_search_finds_snapshot_items() {
        let mut state = UtilitiesTabState {
            market_search: "contaminated nanite compound".to_string(),
            ..Default::default()
        };
        state.ensure_market_rows_cached();
        let matches: Vec<(&'static str, f64, &'static str)> = state
            .cached_market_rows
            .iter()
            .copied()
            .filter(|(name, _, _)| name.eq_ignore_ascii_case("Contaminated Nanite Compound"))
            .collect();
        assert_eq!(
            matches.len(),
            1,
            "expected exactly one Contaminated Nanite Compound row, got {matches:?}"
        );
        let (_name, price, category) = matches[0];
        assert!(price > 0.0, "expected positive snapshot price, got {price}");
        assert_eq!(category, "Market Snapshot");
    }

    #[test]
    fn market_index_empty_query_excludes_snapshot_bulk() {
        let mut state = UtilitiesTabState::default();
        state.ensure_market_rows_cached();
        assert!(
            !state.cached_market_rows.is_empty(),
            "expected curated rows for empty query"
        );
        assert!(
            state
                .cached_market_rows
                .iter()
                .all(|(_, _, category)| *category != "Market Snapshot"),
            "empty query must not include Market Snapshot rows"
        );
    }

    #[test]
    fn long_killmails_and_exports_stay_inside_the_panel() {
        let ctx = egui::Context::default();
        theme::apply_angel_cartel_theme(&ctx);
        let bus = EventBus::new();
        let mut state = UtilitiesTabState {
            km_input: "Cargo item\n".repeat(150),
            ..Default::default()
        };
        state.km_report.eft_export = "Module\n".repeat(150);
        state.km_report.victim = "Long name ".repeat(80);
        for size in [egui::vec2(640., 275.), egui::vec2(1280., 640.)] {
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(ctx, |ui| {
                            let used = ui
                                .scope(|ui| show_killmail(ui, &mut state, &bus))
                                .response
                                .rect
                                .size();
                            assert!(
                                used.x <= size.x + 1. && used.y <= size.y + 1.,
                                "{size:?}: {used:?}"
                            );
                        });
                });
            }
        }
    }
    #[test]
    fn utilities_strip_stays_on_one_row() {
        let ctx = egui::Context::default();
        theme::apply_angel_cartel_theme(&ctx);
        let mut state = UtilitiesTabState::default();
        for width in [340., 420., 600., 760., 960., 1120., 1360.] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 300.),
                )),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        let used = ui
                            .scope(|ui| show_subtab_bar(ui, &mut state))
                            .response
                            .rect
                            .size();
                        assert!(
                            (used.x - width).abs() < 2. && used.y <= 29.,
                            "{width}: {used:?}"
                        );
                    });
            });
        }
    }
    #[test]
    fn market_index_search_dedupes_curated_items() {
        let mut state = UtilitiesTabState {
            market_search: "tritanium".to_string(),
            ..Default::default()
        };
        state.ensure_market_rows_cached();
        let matches: Vec<(&'static str, f64, &'static str)> = state
            .cached_market_rows
            .iter()
            .copied()
            .filter(|(name, _, _)| name.eq_ignore_ascii_case("Tritanium"))
            .collect();
        assert_eq!(
            matches.len(),
            1,
            "expected exactly one Tritanium row, got {matches:?}"
        );
        let (_name, _price, category) = matches[0];
        assert_eq!(category, "Refined Mineral");
    }
}
