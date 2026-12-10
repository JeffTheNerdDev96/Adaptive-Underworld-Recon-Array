// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 7: Industrial & Tactical Utilities Multi-Suite (All 6 Sub-Tabs)

use crate::core::eve_data::eve_data;
use crate::core::events::{AppEvent, EventBus};
use crate::subsystems::combat::CombatService;
use crate::subsystems::utilities::{
    KillmailReport, PiCalculation, ReprocessingReport, SurveyScanReport, ValuationReport,
    appraise_cargo_with_options, calculate_pi, calculate_reprocessing, list_pi_commodities_slice,
    parse_killmail, parse_survey_scan,
};
use crate::ui::theme;
use egui::{CornerRadius, RichText, ScrollArea, Stroke};
use std::time::{Duration, Instant};

const DEBOUNCE_DELAY: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UtilSubTab {
    Valuation,
    Reprocessing,
    SurveyMining,
    Killmail,
    PlanetaryIndustry,
    MarketIndex,
}

pub struct UtilitiesTabState {
    pub active_sub: UtilSubTab,
    pub cargo_input: String,
    pub use_tier_fallback: bool,
    pub valuation: ValuationReport,
    pub ore_name: String,
    pub ore_units: u64,
    pub yield_pct: f64,
    pub tax_pct: f64,
    pub reproc_report: Option<ReprocessingReport>,
    pub survey_input: String,
    pub laser_m3: f64,
    pub cycle_sec: f64,
    pub laser_count: usize,
    pub survey_report: SurveyScanReport,
    pub km_input: String,
    pub km_report: KillmailReport,
    pub pi_commodity: String,
    pub pi_units: u64,
    pub poco_tax: f64,
    pub pi_calc: PiCalculation,
    pub market_search: String,
    initialized: bool,
    val_dirty_since: Option<Instant>,
    km_dirty_since: Option<Instant>,
    cached_market_query: Option<String>,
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

    fn ensure_market_rows_cached(&mut self) {
        if self.cached_market_query.as_deref() == Some(self.market_search.as_str()) {
            return;
        }
        self.cached_market_query = Some(self.market_search.clone());
        let q = self.market_search.trim().to_ascii_lowercase();
        let market = &eve_data().market;

        self.cached_market_rows.clear();
        for (name, &price) in &market.mineral_prices {
            if q.is_empty()
                || name.to_ascii_lowercase().contains(&q)
                || "refined mineral".contains(&q)
            {
                self.cached_market_rows
                    .push((name.as_str(), price, "Refined Mineral"));
            }
        }
        for (name, &price) in &market.baseline_item_prices {
            if q.is_empty()
                || name.to_ascii_lowercase().contains(&q)
                || "standard market".contains(&q)
            {
                self.cached_market_rows
                    .push((name.as_str(), price, "Standard Market"));
            }
        }
        self.cached_market_rows.sort_by(|a, b| a.0.cmp(b.0));
    }
}

fn had_paste_event(ui: &egui::Ui) -> bool {
    ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))))
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut UtilitiesTabState,
    combat: &mut CombatService,
    bus: &EventBus,
) {
    state.ensure_initialized();

    let subtabs = [
        (UtilSubTab::Valuation, "Cargo & Loot Valuation"),
        (UtilSubTab::Reprocessing, "Reprocessing & Refining"),
        (UtilSubTab::SurveyMining, "Survey Scan & Mining Ledger"),
        (UtilSubTab::Killmail, "Killmail Importer & EFT"),
        (UtilSubTab::PlanetaryIndustry, "Planetary Industry (PI)"),
        (UtilSubTab::MarketIndex, "Item & Price Index"),
    ];

    ui.horizontal_wrapped(|ui| {
        for (sub, label) in subtabs {
            let sel = state.active_sub == sub;
            let btn = egui::Button::new(
                RichText::new(label)
                    .color(if sel {
                        theme::BONE_WHITE
                    } else {
                        theme::BONE_MUTED
                    })
                    .size(12.0)
                    .strong(),
            )
            .fill(if sel {
                theme::BURNT_IRON_LIGHT
            } else {
                theme::BLACKENED_METAL
            })
            .stroke(Stroke::new(
                1.0_f32,
                if sel {
                    theme::BURNT_IRON_BORDER
                } else {
                    theme::GRAPHITE
                },
            ))
            .corner_radius(CornerRadius {
                nw: 5,
                ne: 5,
                sw: 0,
                se: 0,
            });
            if ui.add(btn).clicked() {
                state.active_sub = sub;
            }
        }
    });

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

fn show_valuation(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
    ui.label(
        RichText::new("Paste EVE Inventory, Cargo Hold, or Loot Clipboard:")
            .color(theme::BONE_WHITE)
            .strong()
            .small(),
    );
    let r = ui.add(
        egui::TextEdit::multiline(&mut state.cargo_input)
            .desired_width(f32::INFINITY)
            .desired_rows(5)
            .code_editor()
            .hint_text("Paste tab-separated inventory rows, '100x Tritanium', or '10 Sabre'..."),
    );
    if r.changed() {
        if had_paste_event(ui) {
            state.val_dirty_since = None;
            state.valuation =
                appraise_cargo_with_options(&state.cargo_input, state.use_tier_fallback);
        } else {
            state.val_dirty_since = Some(Instant::now());
            ui.ctx()
                .request_repaint_after(DEBOUNCE_DELAY + Duration::from_millis(5));
        }
    } else if let Some(since) = state.val_dirty_since {
        if since.elapsed() >= DEBOUNCE_DELAY {
            state.val_dirty_since = None;
            state.valuation =
                appraise_cargo_with_options(&state.cargo_input, state.use_tier_fallback);
        } else {
            ui.ctx().request_repaint_after(
                DEBOUNCE_DELAY.saturating_sub(since.elapsed()) + Duration::from_millis(5),
            );
        }
    }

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
                    .color(theme::BONE_WHITE)
                    .small()
                    .strong(),
                );
            });
        });
    });

    let tbl_h = (ui.available_height() - 8.0).max(160.0);
    theme::well_frame().show(ui, |ui| {
        let avail_w = ui.available_width();
        ui.set_min_size(egui::vec2(avail_w, tbl_h));
        let c_name = (avail_w * 0.30).max(110.0);
        let c_cat = (avail_w * 0.16).max(80.0);
        let c_qty = (avail_w * 0.11).max(60.0);
        let c_unit = (avail_w * 0.15).max(76.0);
        let c_tot = (avail_w * 0.16).max(80.0);
        let c_vol = (avail_w - c_name - c_cat - c_qty - c_unit - c_tot - 28.0).max(64.0);

        ui.horizontal(|ui| {
            ui.add_sized(
                [c_name, 18.0],
                egui::Label::new(RichText::new("Item Name").strong().small()),
            );
            ui.add_sized(
                [c_cat, 18.0],
                egui::Label::new(RichText::new("Category").strong().small()),
            );
            ui.add_sized(
                [c_qty, 18.0],
                egui::Label::new(RichText::new("Quantity").strong().small()),
            );
            ui.add_sized(
                [c_unit, 18.0],
                egui::Label::new(RichText::new("Unit Price (ISK)").strong().small()),
            );
            ui.add_sized(
                [c_tot, 18.0],
                egui::Label::new(RichText::new("Total ISK").strong().small()),
            );
            ui.add_sized(
                [c_vol, 18.0],
                egui::Label::new(RichText::new("Volume (m³)").strong().small()),
            );
        });
        ui.separator();

        let body_h = (tbl_h - 28.0).max(110.0);
        let row_h = 20.0;
        ScrollArea::vertical()
            .id_salt("val_items")
            .max_height(body_h)
            .show_rows(ui, row_h, state.valuation.items.len(), |ui, range| {
                for idx in range {
                    let Some(it) = state.valuation.items.get(idx) else {
                        continue;
                    };
                    ui.horizontal(|ui| {
                        ui.add_sized([c_name, row_h], egui::Label::new(&it.name).truncate());
                        ui.add_sized(
                            [c_cat, row_h],
                            egui::Label::new(
                                RichText::new(&it.category).color(theme::BONE_MUTED).small(),
                            )
                            .truncate(),
                        );
                        ui.add_sized(
                            [c_qty, row_h],
                            egui::Label::new(it.quantity.to_string()).truncate(),
                        );
                        ui.add_sized(
                            [c_unit, row_h],
                            egui::Label::new(if it.priced {
                                theme::format_isk(it.unit_price_isk)
                            } else {
                                "—".to_string()
                            })
                            .truncate(),
                        );
                        ui.add_sized(
                            [c_tot, row_h],
                            egui::Label::new(if it.priced {
                                theme::format_isk(it.total_isk)
                            } else {
                                "Unpriced".to_string()
                            })
                            .truncate(),
                        );
                        ui.add_sized(
                            [c_vol, row_h],
                            egui::Label::new(format!("{:.1}", it.total_m3)).truncate(),
                        );
                    });
                }
            });
    });
}

fn show_reprocessing(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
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
                .hint_text("or type Compressed..."),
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

    if let Some(ref rep) = state.reproc_report {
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
        theme::well_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::Grid::new("reproc_grid")
                .striped(true)
                .min_col_width(120.0)
                .show(ui, |ui| {
                    ui.label(RichText::new("Mineral").strong());
                    ui.label(RichText::new("Yield Qty").strong());
                    ui.label(RichText::new("Unit Price (ISK)").strong());
                    ui.label(RichText::new("Est. ISK").strong());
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
    } else {
        ui.label(RichText::new("Ore not found in offline SDE table.").color(theme::CARTEL_ALERT));
    }
}

fn show_survey(ui: &mut egui::Ui, state: &mut UtilitiesTabState, combat: &mut CombatService) {
    ui.columns(2, |cols| {
        cols[0].label(
            RichText::new("SURVEY SCANNER DEPLETION PLANNER")
                .color(theme::BONE_WHITE)
                .strong()
                .small(),
        );
        cols[0].horizontal_wrapped(|ui| {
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
        cols[0].add(
            egui::TextEdit::multiline(&mut state.survey_input)
                .desired_width(f32::INFINITY)
                .desired_rows(5)
                .code_editor()
                .hint_text("Paste EVE Survey Scanner results (Ore\\tQty\\tVolume m3\\tDistance)..."),
        );
        cols[0].label(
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
        theme::well_frame().show(&mut cols[0], |ui| {
            let avail_w = ui.available_width();
            let avail_h = (ui.available_height() - 10.0).max(120.0);
            ui.set_min_size(egui::vec2(avail_w, avail_h));
            let c_ore = (avail_w * 0.30).max(80.0);
            let c_units = (avail_w * 0.18).max(56.0);
            let c_m3 = (avail_w * 0.17).max(52.0);
            let c_cyc = (avail_w * 0.15).max(46.0);
            let c_dist = (avail_w - c_ore - c_units - c_m3 - c_cyc - 24.0).max(54.0);

            ui.horizontal(|ui| {
                ui.add_sized([c_ore, 18.0], egui::Label::new(RichText::new("Ore").strong().small()));
                ui.add_sized([c_units, 18.0], egui::Label::new(RichText::new("Units").strong().small()));
                ui.add_sized([c_m3, 18.0], egui::Label::new(RichText::new("m³").strong().small()));
                ui.add_sized([c_cyc, 18.0], egui::Label::new(RichText::new("Cycles").strong().small()));
                ui.add_sized([c_dist, 18.0], egui::Label::new(RichText::new("Dist").strong().small()));
            });
            ui.separator();

            let body_h = (avail_h - 28.0).max(80.0);
            let row_h = 20.0;
            ScrollArea::vertical()
                .id_salt("survey_rocks")
                .max_height(body_h)
                .show_rows(ui, row_h, state.survey_report.rocks.len(), |ui, range| {
                    for idx in range {
                        let Some(r) = state.survey_report.rocks.get(idx) else {
                            continue;
                        };
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [c_ore, row_h],
                                egui::Label::new(RichText::new(&r.ore_name).small()).truncate(),
                            );
                            ui.add_sized(
                                [c_units, row_h],
                                egui::Label::new(RichText::new(r.units.to_string()).small())
                                    .truncate(),
                            );
                            ui.add_sized(
                                [c_m3, row_h],
                                egui::Label::new(
                                    RichText::new(format!("{:.1}", r.volume_m3)).small(),
                                )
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

        let ledger = combat.mining_ledger_summary();
        cols[1].horizontal(|ui| {
            ui.label(
                RichText::new("LIVE GAMELOG MINING LEDGER")
                    .color(theme::HUD_CYAN)
                    .strong()
                    .small(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::slate_button("Reset Ledger")).clicked() {
                    combat.clear_mining_ledger();
                }
            });
        });
        cols[1].horizontal_wrapped(|ui| {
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
        theme::well_frame().show(&mut cols[1], |ui| {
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
            } else {
                let c_ore = (avail_w * 0.28).max(80.0);
                let c_cyc = (avail_w * 0.14).max(46.0);
                let c_units = (avail_w * 0.18).max(58.0);
                let c_vol = (avail_w * 0.20).max(64.0);
                let c_isk = (avail_w - c_ore - c_cyc - c_units - c_vol - 24.0).max(66.0);

                ui.horizontal(|ui| {
                    ui.add_sized([c_ore, 18.0], egui::Label::new(RichText::new("Ore Type").strong().small()));
                    ui.add_sized([c_cyc, 18.0], egui::Label::new(RichText::new("Cycles").strong().small()));
                    ui.add_sized([c_units, 18.0], egui::Label::new(RichText::new("Units").strong().small()));
                    ui.add_sized([c_vol, 18.0], egui::Label::new(RichText::new("Volume (m³)").strong().small()));
                    ui.add_sized([c_isk, 18.0], egui::Label::new(RichText::new("Est. ISK").strong().small()));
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
                                    egui::Label::new(RichText::new(cycles.to_string()).small())
                                        .truncate(),
                                );
                                ui.add_sized(
                                    [c_units, row_h],
                                    egui::Label::new(RichText::new(units.to_string()).small())
                                        .truncate(),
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
            }
        });
    });
}

fn show_killmail(ui: &mut egui::Ui, state: &mut UtilitiesTabState, bus: &EventBus) {
    ui.columns(2, |cols| {
        cols[0].label(
            RichText::new("Paste EVE Killmail or zKillboard Report:")
                .color(theme::BONE_WHITE)
                .strong()
                .small(),
        );
        let r = cols[0].add(
            egui::TextEdit::multiline(&mut state.km_input)
                .desired_width(f32::INFINITY)
                .desired_rows(15)
                .code_editor(),
        );
        if cols[0]
            .add(theme::crimson_button("Parse Killmail"))
            .clicked()
        {
            state.km_dirty_since = None;
            state.km_report = parse_killmail(&state.km_input);
        } else if r.changed() {
            if had_paste_event(&cols[0]) {
                state.km_dirty_since = None;
                state.km_report = parse_killmail(&state.km_input);
            } else {
                state.km_dirty_since = Some(Instant::now());
                cols[0]
                    .ctx()
                    .request_repaint_after(DEBOUNCE_DELAY + Duration::from_millis(5));
            }
        } else if let Some(since) = state.km_dirty_since {
            if since.elapsed() >= DEBOUNCE_DELAY {
                state.km_dirty_since = None;
                state.km_report = parse_killmail(&state.km_input);
            } else {
                cols[0].ctx().request_repaint_after(
                    DEBOUNCE_DELAY.saturating_sub(since.elapsed()) + Duration::from_millis(5),
                );
            }
        }

        cols[1].horizontal_wrapped(|ui| {
            let val_part = if state.km_report.total_value_isk.is_empty() {
                String::new()
            } else {
                format!(" | Value: {}", state.km_report.total_value_isk)
            };
            let dmg_part = if state.km_report.total_damage.is_empty() {
                String::new()
            } else {
                format!(" | Dmg: {}", state.km_report.total_damage)
            };
            ui.label(
                RichText::new(format!(
                    "Victim: {} | Ship: {} | System: {}{}{}",
                    state.km_report.victim,
                    state.km_report.ship_hull,
                    state.km_report.system,
                    val_part,
                    dmg_part
                ))
                .color(theme::HUD_AMBER)
                .strong()
                .small(),
            );
            if !state.km_report.eft_export.is_empty() {
                if ui.add(theme::slate_button("📋 Copy EFT")).clicked() {
                    ui.ctx().copy_text(state.km_report.eft_export.clone());
                }
                if ui
                    .add(theme::crimson_button("Open in Fitting ->"))
                    .clicked()
                {
                    bus.publish(AppEvent::ImportEftToFitting {
                        eft_text: state.km_report.eft_export.clone(),
                    });
                }
            }
        });
        let mut readonly_eft: &str = state.km_report.eft_export.as_str();
        cols[1].add(
            egui::TextEdit::multiline(&mut readonly_eft)
                .desired_width(f32::INFINITY)
                .desired_rows(15)
                .code_editor(),
        );
    });
}

fn show_pi(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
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
    theme::well_frame().show(ui, |ui| {
        let avail_w = ui.available_width();
        ui.set_width(avail_w);
        ui.label(
            RichText::new(format!(
                "{} ({}) — Output Volume: {:.1} m³  |  Export Tax: {}  |  Import Tax: {}",
                state.pi_calc.commodity,
                state.pi_calc.tier,
                state.pi_calc.total_m3,
                theme::format_isk(state.pi_calc.poco_export_tax_isk),
                theme::format_isk(state.pi_calc.poco_import_tax_isk)
            ))
            .size(13.0)
            .color(theme::HUD_AMBER)
            .strong(),
        );
        ui.separator();

        let c_comm = (avail_w * 0.30).max(110.0);
        let c_tier = (avail_w * 0.12).max(52.0);
        let c_per = (avail_w * 0.18).max(80.0);
        let c_daily = (avail_w * 0.20).max(90.0);
        let c_vol = (avail_w - c_comm - c_tier - c_per - c_daily - 24.0).max(80.0);

        ui.horizontal(|ui| {
            ui.add_sized(
                [c_comm, 18.0],
                egui::Label::new(RichText::new("Commodity").strong().small()),
            );
            ui.add_sized(
                [c_tier, 18.0],
                egui::Label::new(RichText::new("Tier").strong().small()),
            );
            ui.add_sized(
                [c_per, 18.0],
                egui::Label::new(RichText::new("Units / Product").strong().small()),
            );
            ui.add_sized(
                [c_daily, 18.0],
                egui::Label::new(RichText::new("Daily Units Required").strong().small()),
            );
            ui.add_sized(
                [c_vol, 18.0],
                egui::Label::new(RichText::new("Daily Volume (m³)").strong().small()),
            );
        });
        ui.separator();

        let tbl_h = (ui.available_height() - 16.0).max(160.0);
        let inter_len = state.pi_calc.intermediate_demands.len();
        let total_rows = inter_len + state.pi_calc.raw_p0_demands.len();
        let row_h = 20.0;
        ScrollArea::vertical()
            .id_salt("pi_demands_scroll")
            .max_height(tbl_h)
            .show_rows(ui, row_h, total_rows, |ui, range| {
                for idx in range {
                    let row_opt = if idx < inter_len {
                        state.pi_calc.intermediate_demands.get(idx)
                    } else {
                        state.pi_calc.raw_p0_demands.get(idx - inter_len)
                    };
                    let Some(row) = row_opt else {
                        continue;
                    };
                    ui.horizontal(|ui| {
                        ui.add_sized([c_comm, row_h], egui::Label::new(&row.commodity).truncate());
                        ui.add_sized(
                            [c_tier, row_h],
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
                            [c_per, row_h],
                            egui::Label::new(format!("{:.1}", row.units_per_product)).truncate(),
                        );
                        ui.add_sized(
                            [c_daily, row_h],
                            egui::Label::new(row.daily_units_needed.to_string()).truncate(),
                        );
                        ui.add_sized(
                            [c_vol, row_h],
                            egui::Label::new(format!("{:.1}", row.daily_volume_m3)).truncate(),
                        );
                    });
                }
            });
    });
}

fn show_market_index(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
    ui.horizontal(|ui| {
        ui.label("Search Offline SDE Price Index:");
        ui.add(
            egui::TextEdit::singleline(&mut state.market_search)
                .desired_width(260.0)
                .hint_text("Search item name or 'mineral'..."),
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
                egui::Label::new(RichText::new("Item / Mineral").strong()),
            );
            ui.add_sized(
                [c_price, 18.0],
                egui::Label::new(RichText::new("Baseline ISK").strong()),
            );
            ui.add_sized(
                [c_cat, 18.0],
                egui::Label::new(RichText::new("Category / Type").strong()),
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
