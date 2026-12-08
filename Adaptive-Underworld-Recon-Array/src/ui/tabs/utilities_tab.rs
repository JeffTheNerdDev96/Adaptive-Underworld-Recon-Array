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
    appraise_cargo_with_options, calculate_pi, calculate_reprocessing, list_pi_commodities,
    parse_killmail, parse_survey_scan,
};
use crate::ui::theme;
use egui::{CornerRadius, RichText, ScrollArea, Stroke};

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
}

impl Default for UtilitiesTabState {
    fn default() -> Self {
        let first_pi = list_pi_commodities()
            .first()
            .map(|(n, _)| n.clone())
            .unwrap_or_else(|| "Water".to_string());
        let pi_calc = calculate_pi(&first_pi, 1000, 10.0);
        Self {
            active_sub: UtilSubTab::Valuation,
            cargo_input: String::new(),
            use_tier_fallback: false,
            valuation: ValuationReport::default(),
            ore_name: "Concentrated Veldspar".to_string(),
            ore_units: 10_000,
            yield_pct: 78.5,
            tax_pct: 2.0,
            reproc_report: calculate_reprocessing("Concentrated Veldspar", 10_000, 78.5, 2.0),
            survey_input: String::new(),
            laser_m3: 1500.0,
            cycle_sec: 180.0,
            laser_count: 2,
            survey_report: SurveyScanReport::default(),
            km_input: String::new(),
            km_report: KillmailReport::default(),
            pi_commodity: first_pi,
            pi_units: 1000,
            poco_tax: 10.0,
            pi_calc,
            market_search: String::new(),
        }
    }
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut UtilitiesTabState,
    combat: &mut CombatService,
    bus: &EventBus,
) {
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
        state.valuation = appraise_cargo_with_options(&state.cargo_input, state.use_tier_fallback);
    }

    ui.horizontal_wrapped(|ui| {
        if ui.add(theme::crimson_button("Appraise Cargo")).clicked() {
            state.valuation =
                appraise_cargo_with_options(&state.cargo_input, state.use_tier_fallback);
        }
        if ui.add(theme::slate_button("Clear")).clicked() {
            state.cargo_input.clear();
            state.valuation = ValuationReport::default();
        }
        if ui
            .checkbox(&mut state.use_tier_fallback, "Estimate Unknown Tiers")
            .changed()
        {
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
        ui.set_min_size(egui::vec2(ui.available_width(), tbl_h));
        ScrollArea::vertical()
            .id_salt("val_items")
            .max_height(tbl_h)
            .show(ui, |ui| {
                egui::Grid::new("val_grid")
                    .striped(true)
                    .min_col_width(96.0)
                    .show(ui, |ui| {
                        ui.label(RichText::new("Item Name").strong().small());
                        ui.label(RichText::new("Category").strong().small());
                        ui.label(RichText::new("Quantity").strong().small());
                        ui.label(RichText::new("Unit Price (ISK)").strong().small());
                        ui.label(RichText::new("Total ISK").strong().small());
                        ui.label(RichText::new("Volume (m³)").strong().small());
                        ui.end_row();
                        for it in &state.valuation.items {
                            ui.label(&it.name);
                            ui.label(RichText::new(&it.category).color(theme::BONE_MUTED).small());
                            ui.label(it.quantity.to_string());
                            ui.label(if it.priced {
                                theme::format_isk(it.unit_price_isk)
                            } else {
                                "—".to_string()
                            });
                            ui.label(if it.priced {
                                theme::format_isk(it.total_isk)
                            } else {
                                "Unpriced".to_string()
                            });
                            ui.label(format!("{:.1}", it.total_m3));
                            ui.end_row();
                        }
                    });
            });
    });
}

fn show_reprocessing(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
    let all_ores = eve_data().all_ore_names_sorted();
    let mut changed = false;

    ui.horizontal_wrapped(|ui| {
        ui.label("Ore:");
        egui::ComboBox::from_id_salt("reproc_ore_combo")
            .selected_text(&state.ore_name)
            .width(210.0)
            .show_ui(ui, |ui| {
                for ore in &all_ores {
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
            ui.label(
                RichText::new(format!(
                    "Raw Ore Value: {}  |  Refine vs Sell Net Gain: {:+} ISK ({:+.1}%)",
                    theme::format_isk(rep.raw_ore_value_isk),
                    rep.net_gain_isk.round() as i64,
                    rep.profit_margin_pct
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
                        let up = *rep.mineral_unit_prices.get(m).unwrap_or(&0.0);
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
            ui.set_min_size(egui::vec2(ui.available_width(), (ui.available_height() - 10.0).max(120.0)));
            ScrollArea::vertical().id_salt("survey_rocks").show(ui, |ui| {
                egui::Grid::new("survey_grid").striped(true).min_col_width(72.0).show(ui, |ui| {
                    ui.label(RichText::new("Ore").strong().small());
                    ui.label(RichText::new("Units").strong().small());
                    ui.label(RichText::new("m³").strong().small());
                    ui.label(RichText::new("Cycles").strong().small());
                    ui.label(RichText::new("Dist").strong().small());
                    ui.end_row();
                    for r in &state.survey_report.rocks {
                        ui.label(RichText::new(&r.ore_name).small());
                        ui.label(RichText::new(r.units.to_string()).small());
                        ui.label(RichText::new(format!("{:.1}", r.volume_m3)).small());
                        ui.label(RichText::new(r.cycles_ceil.to_string()).small());
                        ui.label(RichText::new(&r.distance).small());
                        ui.end_row();
                    }
                });
            });
        });

        let ledger = combat.mining_ledger_summary();
        cols[1].horizontal(|ui| {
            ui.label(RichText::new("LIVE GAMELOG MINING LEDGER").color(theme::HUD_CYAN).strong().small());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::slate_button("Reset Ledger")).clicked() {
                    combat.clear_mining_ledger();
                }
            });
        });
        cols[1].horizontal_wrapped(|ui| {
            theme::status_pill(ui, &format!("Mined: {:.1} m³", ledger.total_m3), theme::HUD_CYAN, theme::VOID_PANEL, theme::GRAPHITE_LIGHT);
            theme::status_pill(ui, &format!("Est: {}", theme::format_isk(ledger.total_isk)), theme::STATUS_ONLINE, theme::VOID_PANEL, theme::GRAPHITE_LIGHT);
            theme::status_pill(
                ui,
                &format!("{:.0} m³/hr  |  {}/hr", ledger.m3_per_hour, theme::format_isk(ledger.isk_per_hour)),
                theme::HUD_AMBER,
                theme::VOID_PANEL,
                theme::GRAPHITE_LIGHT,
            );
        });
        theme::well_frame().show(&mut cols[1], |ui| {
            ui.set_min_size(egui::vec2(ui.available_width(), (ui.available_height() - 10.0).max(160.0)));
            ScrollArea::vertical().id_salt("mining_ledger_scroll").show(ui, |ui| {
                if ledger.by_ore.is_empty() {
                    ui.label(
                        RichText::new("No live mining cycles recorded yet. Enable Combat/Gamelog watching to track real-time ore yields.")
                            .color(theme::BONE_MUTED)
                            .italics()
                            .small(),
                    );
                } else {
                    egui::Grid::new("mining_ledger_grid").striped(true).min_col_width(72.0).show(ui, |ui| {
                        ui.label(RichText::new("Ore Type").strong().small());
                        ui.label(RichText::new("Cycles").strong().small());
                        ui.label(RichText::new("Units").strong().small());
                        ui.label(RichText::new("Volume (m³)").strong().small());
                        ui.label(RichText::new("Est. ISK").strong().small());
                        ui.end_row();
                        for (ore, units, m3, isk, cycles) in &ledger.by_ore {
                            ui.label(RichText::new(ore).small());
                            ui.label(RichText::new(cycles.to_string()).small());
                            ui.label(RichText::new(units.to_string()).small());
                            ui.label(RichText::new(format!("{:.1}", m3)).small());
                            ui.label(RichText::new(theme::format_isk(*isk)).color(theme::STATUS_ONLINE).small());
                            ui.end_row();
                        }
                    });
                }
            });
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
            || r.changed()
        {
            state.km_report = parse_killmail(&state.km_input);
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
        cols[1].add(
            egui::TextEdit::multiline(&mut state.km_report.eft_export)
                .desired_width(f32::INFINITY)
                .desired_rows(15)
                .code_editor(),
        );
    });
}

fn show_pi(ui: &mut egui::Ui, state: &mut UtilitiesTabState) {
    let all_pi = list_pi_commodities();
    ui.horizontal_wrapped(|ui| {
        ui.label("Commodity:");
        egui::ComboBox::from_id_salt("pi_combo")
            .selected_text(&state.pi_commodity)
            .show_ui(ui, |ui| {
                for (name, tier) in &all_pi {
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
        ui.set_width(ui.available_width());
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
        let tbl_h = (ui.available_height() - 16.0).max(160.0);
        ScrollArea::vertical()
            .id_salt("pi_demands_scroll")
            .max_height(tbl_h)
            .show(ui, |ui| {
                egui::Grid::new("pi_demands_grid")
                    .striped(true)
                    .min_col_width(110.0)
                    .show(ui, |ui| {
                        ui.label(RichText::new("Commodity").strong().small());
                        ui.label(RichText::new("Tier").strong().small());
                        ui.label(RichText::new("Units / Product").strong().small());
                        ui.label(RichText::new("Daily Units Required").strong().small());
                        ui.label(RichText::new("Daily Volume (m³)").strong().small());
                        ui.end_row();
                        for row in state
                            .pi_calc
                            .intermediate_demands
                            .iter()
                            .chain(state.pi_calc.raw_p0_demands.iter())
                        {
                            ui.label(&row.commodity);
                            ui.label(
                                RichText::new(&row.tier)
                                    .color(if row.tier == "P0" {
                                        theme::HUD_CYAN
                                    } else {
                                        theme::HUD_AMBER
                                    })
                                    .strong(),
                            );
                            ui.label(format!("{:.1}", row.units_per_product));
                            ui.label(row.daily_units_needed.to_string());
                            ui.label(format!("{:.1}", row.daily_volume_m3));
                            ui.end_row();
                        }
                    });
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
    let q = state.market_search.trim().to_lowercase();
    let market = &eve_data().market;

    let mut rows: Vec<(String, f64, &'static str)> = Vec::new();
    for (name, &price) in &market.mineral_prices {
        if q.is_empty() || name.to_lowercase().contains(&q) || "refined mineral".contains(&q) {
            rows.push((name.clone(), price, "Refined Mineral"));
        }
    }
    for (name, val) in &market.baseline_item_prices {
        if q.is_empty() || name.to_lowercase().contains(&q) || "standard market".contains(&q) {
            let price = val
                .as_f64()
                .or_else(|| val.get("price").and_then(|v| v.as_f64()))
                .unwrap_or(0.0);
            rows.push((name.clone(), price, "Standard Market"));
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));

    let h = (ui.available_height() - 10.0).max(160.0);
    theme::well_frame().show(ui, |ui| {
        ui.set_min_size(egui::vec2(ui.available_width(), h));
        ScrollArea::vertical()
            .id_salt("market_idx_scroll")
            .max_height(h)
            .show(ui, |ui| {
                egui::Grid::new("market_idx_grid")
                    .striped(true)
                    .min_col_width(180.0)
                    .show(ui, |ui| {
                        ui.label(RichText::new("Item / Mineral").strong());
                        ui.label(RichText::new("Baseline ISK").strong());
                        ui.label(RichText::new("Category / Type").strong());
                        ui.end_row();
                        for (name, price, cat) in &rows {
                            ui.label(name);
                            ui.label(theme::format_isk(*price));
                            ui.label(RichText::new(*cat).color(theme::BONE_MUTED).small());
                            ui.end_row();
                        }
                    });
            });
    });
}
