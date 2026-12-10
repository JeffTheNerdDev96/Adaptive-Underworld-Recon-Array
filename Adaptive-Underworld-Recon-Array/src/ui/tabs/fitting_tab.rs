// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 8: Fitting Lab & CCP SDE Dogma Engine (3-column layout)

use crate::core::eve_data::eve_data;
use crate::subsystems::dogma_engine::dogma_sde;
use crate::subsystems::fitting::{
    FitStats, FittedModule, ShipFit, calculate_fit_stats, export_eft, parse_eft,
    validate_module_addition,
};
use crate::ui::theme;
use egui::{Color32, ProgressBar, RichText, ScrollArea, Stroke};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedFitEntry {
    pub name: String,
    pub hull: String,
    pub eft: String,
}

fn saved_fits_path() -> PathBuf {
    let dir = crate::core::paths::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    dir.join("aura_saved_fits.json")
}

fn load_saved_fits() -> Vec<SavedFitEntry> {
    if let Ok(text) = std::fs::read_to_string(saved_fits_path())
        && let Ok(list) = serde_json::from_str::<Vec<SavedFitEntry>>(&text)
    {
        return list;
    }
    Vec::new()
}

fn persist_saved_fits(list: &[SavedFitEntry]) {
    if let Ok(json) = serde_json::to_string_pretty(list) {
        let _ = std::fs::write(saved_fits_path(), json);
    }
}

/// Estimate offline ISK cost of hull + all fitted modules + drones using bundled `market.json`.
pub fn estimate_fit_isk(fit: &ShipFit) -> f64 {
    let data = eve_data();
    let mut total = data
        .lookup_item_price(&fit.hull)
        .map(|(_, p, _)| p)
        .unwrap_or(0.0);
    for slot in fit
        .high_slots
        .iter()
        .chain(fit.med_slots.iter())
        .chain(fit.low_slots.iter())
        .chain(fit.rig_slots.iter())
        .chain(fit.sub_slots.iter())
    {
        total += data
            .lookup_item_price(&slot.name)
            .map(|(_, p, _)| p)
            .unwrap_or(0.0);
    }
    for drone in &fit.drones {
        let p = data
            .lookup_item_price(&drone.name)
            .map(|(_, p, _)| p)
            .unwrap_or(0.0);
        total += p * (drone.qty as f64);
    }
    total
}

pub struct FittingTabState {
    pub eft_input: String,
    pub fit: ShipFit,
    pub stats: FitStats,
    pub est_isk: f64,
    pub ship_search: String,
    pub module_search: String,
    pub slot_filter: String,
    pub selected_module: Option<String>,
    pub drone_input: String,
    pub cargo_input: String,
    pub fitting_alert: Option<String>,
    pub saved_fits: Vec<SavedFitEntry>,
    pub compare_baseline: Option<(String, FitStats, f64)>,
    cached_charges: std::collections::HashMap<String, Vec<String>>,
    initialized: bool,
}

const DEFAULT_SAMPLE_FIT: &str = "[Cynabal, Angel Recon]\n\nDamage Control II\nGyrostabilizer II\nGyrostabilizer II\nNanofiber Internal Structure II\n\n50MN Quad LiF Restrained Microwarpdrive\nWarp Disruptor II\nLarge Shield Extender II\nMultispectrum Shield Hardener II\n\n425mm AutoCannon II, Hail M\n425mm AutoCannon II, Hail M\n425mm AutoCannon II, Hail M\n425mm AutoCannon II, Hail M\n\nValkyrie II x5";

impl Default for FittingTabState {
    fn default() -> Self {
        // Defer parsing the multi-MB Dogma SDE JSON until the Fitting tab is actually opened
        // or a fit is imported, keeping cold boot instant and lightweight.
        let fit = ShipFit {
            hull: "Cynabal".to_string(),
            fit_name: "Angel Recon".to_string(),
            ..Default::default()
        };
        Self {
            eft_input: DEFAULT_SAMPLE_FIT.to_string(),
            ship_search: "Cynabal".to_string(),
            fit,
            stats: FitStats::default(),
            est_isk: 0.0,
            module_search: String::new(),
            slot_filter: "All slots".to_string(),
            selected_module: None,
            drone_input: String::new(),
            cargo_input: String::new(),
            fitting_alert: None,
            saved_fits: Vec::new(),
            compare_baseline: None,
            cached_charges: std::collections::HashMap::new(),
            initialized: false,
        }
    }
}

impl FittingTabState {
    pub fn ensure_initialized(&mut self) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        self.saved_fits = load_saved_fits();
        self.fit = parse_eft(DEFAULT_SAMPLE_FIT);
        self.ship_search = self.fit.hull.clone();
        self.stats = calculate_fit_stats(&self.fit);
        self.est_isk = estimate_fit_isk(&self.fit);
    }

    pub fn load_eft(&mut self, eft: &str) {
        if !self.initialized {
            self.initialized = true;
            self.saved_fits = load_saved_fits();
        }
        self.eft_input = eft.to_string();
        let skill_level = self.fit.skill_level;
        let impl_set = self.fit.implant_set.clone();
        let booster = self.fit.booster.clone();
        let weather = self.fit.weather_effect.clone();
        let wclass = self.fit.weather_class.clone();
        self.fit = parse_eft(eft);
        self.fit.skill_level = skill_level;
        self.fit.implant_set = impl_set;
        self.fit.booster = booster;
        self.fit.weather_effect = weather;
        self.fit.weather_class = wclass;
        self.ship_search = self.fit.hull.clone();
        self.fitting_alert = None;
        self.stats = calculate_fit_stats(&self.fit);
        self.est_isk = estimate_fit_isk(&self.fit);
    }

    pub fn sync_from_fit(&mut self) {
        self.eft_input = export_eft(&self.fit);
        self.stats = calculate_fit_stats(&self.fit);
        self.est_isk = estimate_fit_isk(&self.fit);
    }

    pub fn fit_module_by_name(&mut self, mod_name: &str) {
        let slot_kind = match validate_module_addition(&self.fit, &self.stats, mod_name) {
            Ok(sk) => {
                self.fitting_alert = None;
                sk
            }
            Err(alert_msg) => {
                self.fitting_alert = Some(alert_msg);
                return;
            }
        };
        let fm = FittedModule {
            name: mod_name.to_string(),
            charge: None,
            online: true,
            overheated: false,
            inactive_online: false,
            slot_kind: slot_kind.to_string(),
        };
        match slot_kind {
            "High" => self.fit.high_slots.push(fm),
            "Med" => self.fit.med_slots.push(fm),
            "Low" => self.fit.low_slots.push(fm),
            "Subsystem" => self.fit.sub_slots.push(fm),
            _ => self.fit.rig_slots.push(fm),
        }
        self.sync_from_fit();
    }
}

struct SlotRackSpec<'a> {
    label: &'a str,
    accent: Color32,
    max_slots: usize,
}

fn slot_rack_row(
    ui: &mut egui::Ui,
    spec: SlotRackSpec<'_>,
    slots: &mut Vec<FittedModule>,
    mod_summaries: &[crate::subsystems::dogma_engine::ModuleDogmaSummary],
    cached_charges: &mut std::collections::HashMap<String, Vec<String>>,
) -> (bool, bool) {
    let SlotRackSpec {
        label,
        accent,
        max_slots,
    } = spec;
    let mut changed = false;
    let mut clicked_empty = false;
    let count = max_slots.max(slots.len()).clamp(1, 8);
    let mut remove_idx: Option<usize> = None;
    let mut set_charge: Option<(usize, Option<String>)> = None;
    let mut toggle_online: Option<usize> = None;
    let mut toggle_inactive: Option<usize> = None;
    let mut toggle_overheat: Option<usize> = None;

    ui.horizontal(|ui| {
        egui::Frame::NONE
            .fill(theme::BURNT_IRON_DARK)
            .stroke(Stroke::new(1.0_f32, accent))
            .inner_margin(egui::Margin::symmetric(6, 12))
            .corner_radius(egui::CornerRadius::same(4))
            .show(ui, |ui| {
                ui.set_min_width(38.0);
                ui.label(RichText::new(label).color(accent).strong().small());
            });

        let slot_w = ((ui.available_width() - 56.0) / count as f32 - 4.0).clamp(48.0, 74.0);
        for i in 0..count {
            let mod_opt = slots.get(i);
            let display = mod_opt
                .map(|m| {
                    let short: String = m.name.chars().take(10).collect();
                    if let Some(ref c) = m.charge {
                        let c_short: String = c.chars().take(8).collect();
                        format!("{}\n[{}]", short, c_short)
                    } else {
                        short
                    }
                })
                .unwrap_or_default();

            let (fill, stroke_col) = match mod_opt {
                Some(m) if !m.online => (theme::VOID_PANEL, theme::GRAPHITE_LIGHT),
                Some(m) if m.overheated => (theme::CARTEL_CRIMSON_DIM, theme::CARTEL_ALERT),
                Some(m) if m.inactive_online => (theme::VOID_PANEL, theme::BONE_MUTED),
                Some(_) => (theme::VOID_ELEVATED, accent),
                None => (theme::VOID_PANEL, theme::GRAPHITE_LIGHT),
            };

            let btn = egui::Button::new(RichText::new(display).color(theme::BONE_WHITE).small())
                .fill(fill)
                .stroke(Stroke::new(1.0_f32, stroke_col))
                .min_size(egui::vec2(slot_w, 44.0));
            let resp = ui.add(btn);

            if let Some(m) = mod_opt {
                let mut tip = m.name.clone();
                if let Some(ref c) = m.charge {
                    tip.push_str(&format!("\nCharge: {}", c));
                }
                if let Some(ms) = mod_summaries.iter().find(|x| x.name == m.name) {
                    tip.push_str(&format!(
                        "\nCPU: {:.1} tf · PG: {:.1} MW · Cal: {:.0} · Cap: {:.1} GJ",
                        ms.cpu, ms.pg, ms.cal, ms.cap_need
                    ));
                    if ms.optimal_km > 0.0 || ms.falloff_km > 0.0 {
                        tip.push_str(&format!(
                            "\nOptimal: {:.1} km + {:.1} km · Track: {:.3}",
                            ms.optimal_km, ms.falloff_km, ms.tracking
                        ));
                    } else if ms.missile_range_km > 0.0 {
                        tip.push_str(&format!("\nMissile Range: {:.1} km", ms.missile_range_km));
                    }
                    if ms.dps > 0.0 {
                        tip.push_str(&format!("\nDPS: {:.1} · Volley: {:.0}", ms.dps, ms.volley));
                    }
                }
                if !m.online {
                    tip.push_str("\nState: OFFLINE");
                } else if m.overheated {
                    tip.push_str("\nState: OVERHEATED");
                } else if m.inactive_online {
                    tip.push_str("\nState: ONLINE (INACTIVE)");
                }
                tip.push_str("\n(Click to unfit · Right-click for charges & state)");
                let resp = resp.on_hover_text(tip);
                if resp.clicked() {
                    remove_idx = Some(i);
                }
                let mod_name_clone = m.name.clone();
                let is_online = m.online;
                let is_inactive = m.inactive_online;
                let is_oh = m.overheated;
                let has_chg = m.charge.is_some();
                resp.context_menu(|ui| {
                    let charges = cached_charges
                        .entry(mod_name_clone.clone())
                        .or_insert_with(|| dogma_sde().compatible_charges(&mod_name_clone));
                    if !charges.is_empty() {
                        ui.menu_button("Load Charge / Ammo", |ui| {
                            ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                                for c in charges.iter().take(60) {
                                    if ui.button(c).clicked() {
                                        set_charge = Some((i, Some(c.clone())));
                                        ui.close_menu();
                                    }
                                }
                            });
                        });
                        if has_chg && ui.button("Unload Charge").clicked() {
                            set_charge = Some((i, None));
                            ui.close_menu();
                        }
                        ui.separator();
                    }
                    if ui
                        .button(if is_oh {
                            "Stop Overheat"
                        } else {
                            "Overheat Module"
                        })
                        .clicked()
                    {
                        toggle_overheat = Some(i);
                        ui.close_menu();
                    }
                    if ui
                        .button(if is_inactive {
                            "Activate Module (Active)"
                        } else {
                            "Online (Inactive)"
                        })
                        .clicked()
                    {
                        toggle_inactive = Some(i);
                        ui.close_menu();
                    }
                    if ui
                        .button(if is_online {
                            "Offline Module"
                        } else {
                            "Online Module"
                        })
                        .clicked()
                    {
                        toggle_online = Some(i);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Remove Module").clicked() {
                        remove_idx = Some(i);
                        ui.close_menu();
                    }
                });
            } else {
                let resp = resp.on_hover_text("Empty slot — click to fit selected module");
                if resp.clicked() {
                    clicked_empty = true;
                }
            }
        }
    });

    if let Some((idx, chg)) = set_charge
        && let Some(m) = slots.get_mut(idx)
    {
        m.charge = chg;
        changed = true;
    }
    if let Some(idx) = toggle_overheat
        && let Some(m) = slots.get_mut(idx)
    {
        m.overheated = !m.overheated;
        if m.overheated {
            m.online = true;
            m.inactive_online = false;
        }
        changed = true;
    }
    if let Some(idx) = toggle_inactive
        && let Some(m) = slots.get_mut(idx)
    {
        m.inactive_online = !m.inactive_online;
        if m.inactive_online {
            m.online = true;
            m.overheated = false;
        }
        changed = true;
    }
    if let Some(idx) = toggle_online
        && let Some(m) = slots.get_mut(idx)
    {
        m.online = !m.online;
        if !m.online {
            m.overheated = false;
            m.inactive_online = false;
        }
        changed = true;
    }
    if let Some(idx) = remove_idx {
        slots.remove(idx);
        changed = true;
    }
    (changed, clicked_empty)
}

fn show_header(ui: &mut egui::Ui, state: &mut FittingTabState) {
    ui.horizontal(|ui| {
        theme::tab_kicker(ui, "FITTING");
        ui.label(
            RichText::new(&state.fit.hull)
                .color(theme::BONE_WHITE)
                .size(14.0)
                .strong(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let skill_lbl = match state.fit.skill_level {
                5 => "Skills: All V",
                4 => "Skills: All IV",
                _ => "Skills: All 0",
            };
            egui::ComboBox::from_id_salt("fit_skill_level_cb")
                .selected_text(skill_lbl)
                .width(110.0)
                .show_ui(ui, |ui| {
                    for (lvl, txt) in [
                        (5u8, "Skills: All V"),
                        (4u8, "Skills: All IV"),
                        (0u8, "Skills: All 0"),
                    ] {
                        if ui
                            .selectable_label(state.fit.skill_level == lvl, txt)
                            .clicked()
                        {
                            state.fit.skill_level = lvl;
                            state.stats = calculate_fit_stats(&state.fit);
                        }
                    }
                });
            if ui
                .add(
                    egui::TextEdit::singleline(&mut state.fit.fit_name)
                        .desired_width(180.0)
                        .hint_text("Custom Fit"),
                )
                .changed()
            {
                state.eft_input = export_eft(&state.fit);
            }
        });
    });
}

fn show_left_browser(ui: &mut egui::Ui, state: &mut FittingTabState, left_w: f32) {
    egui::SidePanel::left("fit_left_browser")
        .resizable(false)
        .exact_width(left_w)
        .frame(egui::Frame::NONE.inner_margin(egui::Margin { left: 0, right: 8, top: 0, bottom: 0 }))
        .show_inside(ui, |ui| {
            theme::card_frame().show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                ui.label(RichText::new("SHIP").color(theme::BONE_MUTED).small().strong());
                let r_ship = ui.add(
                    egui::TextEdit::singleline(&mut state.ship_search)
                        .desired_width(f32::INFINITY)
                        .hint_text("Search hull (e.g. Cynabal, Loki)..."),
                );
                let ship_q = state.ship_search.trim().to_lowercase();
                if r_ship.changed()
                    && let Some((canon, _)) = eve_data().lookup_ship(&state.ship_search)
                {
                    state.fit.hull = canon.to_string();
                    state.sync_from_fit();
                }
                let mut ship_list: Vec<&String> = eve_data()
                    .ships
                    .ship_database
                    .keys()
                    .filter(|s| ship_q.is_empty() || s.to_lowercase().contains(&ship_q))
                    .collect();
                ship_list.sort();
                egui::ComboBox::from_id_salt("fit_ship_selector_cb")
                    .selected_text(&state.fit.hull)
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for hull_name in ship_list.iter().take(120) {
                            if ui.selectable_label(state.fit.hull == **hull_name, *hull_name).clicked() {
                                state.fit.hull = (*hull_name).clone();
                                state.ship_search = (*hull_name).clone();
                                state.sync_from_fit();
                            }
                        }
                    });

                if let Some((_, info)) = eve_data().lookup_ship(&state.fit.hull) {
                    ui.label(
                        RichText::new(format!("{} · {}", info.ship_class, info.role))
                            .color(theme::BONE_MUTED)
                            .small(),
                    );
                }
                ui.label(
                    RichText::new(format!(
                        "Turrets {}/{} · Launchers {}/{}",
                        state.stats.turrets_used,
                        state.stats.turrets_max,
                        state.stats.launchers_used,
                        state.stats.launchers_max
                    ))
                    .color(theme::BONE_MUTED)
                    .small(),
                );

                ui.add_space(6.0);
                ui.label(RichText::new("MARKET / MODULES").color(theme::BONE_MUTED).small().strong());
                ui.add(
                    egui::TextEdit::singleline(&mut state.module_search)
                        .desired_width(f32::INFINITY)
                        .hint_text("Search 4,065 modules..."),
                );
                egui::ComboBox::from_id_salt("fit_slot_filter")
                    .selected_text(&state.slot_filter)
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for f in ["All slots", "High", "Med", "Low", "Rig", "Subsystem"] {
                            ui.selectable_value(&mut state.slot_filter, f.to_string(), f);
                        }
                    });

                let list_h = (ui.available_height() - 36.0).max(120.0);
                let q = state.module_search.trim().to_lowercase();
                let mut mods: Vec<&String> = eve_data()
                    .modules
                    .canonical_modules
                    .iter()
                    .filter(|(name, m)| {
                        let slot_ok = state.slot_filter == "All slots"
                            || m.slot.eq_ignore_ascii_case(&state.slot_filter);
                        let q_ok = q.is_empty()
                            || name.to_lowercase().contains(&q)
                            || m.category.to_lowercase().contains(&q);
                        slot_ok && q_ok
                    })
                    .map(|(n, _)| n)
                    .collect();
                mods.sort();
                mods.truncate(if q.is_empty() { 250 } else { 400 });

                let mut double_clicked_mod: Option<String> = None;
                theme::well_frame().show(ui, |ui| {
                    ui.set_min_size(egui::vec2(ui.available_width(), list_h));
                    ScrollArea::vertical()
                        .id_salt("fit_mod_list")
                        .max_height(list_h)
                        .show(ui, |ui| {
                            for m_name in mods {
                                let sel = state.selected_module.as_deref() == Some(m_name.as_str());
                                let (row_lbl, tip_txt) = if let Some((_, cm)) = eve_data().lookup_module(m_name) {
                                    let sub = format!(
                                        "{}\n{} · CPU {:.0} · PG {:.0} · Cap {:.0}",
                                        m_name, cm.slot, cm.cpu, cm.powergrid, cm.cap_need
                                    );
                                    let tip = if cm.description.is_empty() {
                                        format!(
                                            "{} ({})\nSlot: {} · CPU {:.1} tf · PG {:.1} MW · Cap {:.1} GJ",
                                            m_name, cm.category, cm.slot, cm.cpu, cm.powergrid, cm.cap_need
                                        )
                                    } else {
                                        format!(
                                            "{} ({})\nSlot: {} · CPU {:.1} tf · PG {:.1} MW · Cap {:.1} GJ\n{}",
                                            m_name, cm.category, cm.slot, cm.cpu, cm.powergrid, cm.cap_need, cm.description
                                        )
                                    };
                                    (sub, tip)
                                } else {
                                    (m_name.clone(), m_name.clone())
                                };
                                let resp = ui
                                    .selectable_label(sel, RichText::new(row_lbl).small())
                                    .on_hover_text(tip_txt);
                                if resp.clicked() {
                                    state.selected_module = Some(m_name.clone());
                                }
                                if resp.double_clicked() {
                                    double_clicked_mod = Some(m_name.clone());
                                }
                            }
                        });
                });

                if let Some(m) = double_clicked_mod {
                    state.fit_module_by_name(&m);
                }

                if ui
                    .add_sized(
                        egui::vec2(ui.available_width(), 26.0),
                        theme::slate_button("Fit to next empty slot"),
                    )
                    .clicked()
                    && let Some(m) = state.selected_module.clone()
                {
                    state.fit_module_by_name(&m);
                }
            });
        });
}

fn show_right_telemetry_stats(ui: &mut egui::Ui, state: &FittingTabState) {
    let s = &state.stats;
    ui.label(
        RichText::new("FITTING")
            .color(theme::BONE_MUTED)
            .small()
            .strong(),
    );
    for (lbl, used, max, unit) in [
        ("CPU", s.cpu_used, s.cpu_max, " tf"),
        ("Powergrid", s.pg_used, s.pg_max, " MW"),
        ("Calibration", s.cal_used, s.cal_max, ""),
    ] {
        let frac = (used / max.max(1.0)) as f32;
        ui.horizontal(|ui| {
            ui.label(RichText::new(lbl).small());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let txt = if unit.is_empty() {
                    format!("{:.0} / {:.0}", used, max)
                } else {
                    format!("{:.1} / {:.1}{}", used, max, unit)
                };
                ui.label(RichText::new(txt).small());
            });
        });
        ui.add(ProgressBar::new(frac.min(1.0)).desired_height(5.0));
    }

    ui.add_space(8.0);
    ui.label(
        RichText::new("OFFENSE & TANK")
            .color(theme::BONE_MUTED)
            .small()
            .strong(),
    );
    ui.label(
        RichText::new(format!(
            "DPS: {:.1}  (Volley: {:.0})",
            s.total_dps, s.alpha_volley
        ))
        .color(theme::HUD_AMBER)
        .strong()
        .small(),
    );
    ui.label(
        RichText::new(format!(
            "Turret {:.1} · Missile {:.1} · Drone {:.1}",
            s.turret_dps, s.missile_dps, s.drone_dps
        ))
        .color(theme::BONE_MUTED)
        .small(),
    );
    ui.label(
        RichText::new(format!(
            "Tank: {:.1} EHP/s (Shld {:.1} · Arm {:.1} · Pass {:.1})",
            s.total_tank_ehps, s.active_shield_ehps, s.active_armor_ehps, s.passive_shield_ehps
        ))
        .color(theme::HUD_CYAN)
        .small(),
    );
    ui.label(
        RichText::new(format!(
            "Drones: {}/5 · {:.0}/{:.0} Mbit/s · {:.0}/{:.0} m³",
            s.active_drones_count,
            s.drone_bw_used,
            s.drone_bw_max,
            s.drone_bay_used,
            s.drone_bay_max
        ))
        .color(theme::BONE_MUTED)
        .small(),
    );

    ui.add_space(8.0);
    ui.label(
        RichText::new("CAPACITOR SIMULATION")
            .color(theme::BONE_MUTED)
            .small()
            .strong(),
    );
    let cap_txt = if s.cap_stable {
        format!("CAP STABLE ({:.1}%)", s.cap_stable_pct)
    } else {
        let secs = s.cap_lasts_seconds.unwrap_or(0.0) as u64;
        format!("DEPLETES IN {}m {:02}s", secs / 60, secs % 60)
    };
    let cap_col = if s.cap_stable {
        theme::STATUS_ONLINE
    } else {
        theme::CARTEL_ALERT
    };
    theme::status_pill(
        ui,
        &cap_txt,
        cap_col,
        if s.cap_stable {
            theme::STATUS_ONLINE_BG
        } else {
            theme::CARTEL_CRIMSON_DIM
        },
        cap_col,
    );
    ui.label(
        RichText::new(format!(
            "{:.0} GJ ({:.1}s) · Peak +{:.1} · Drain -{:.1} GJ/s",
            s.cap_capacity, s.cap_recharge_s, s.cap_peak_gj_s, s.cap_drain_gj_s
        ))
        .color(theme::BONE_MUTED)
        .small(),
    );

    ui.add_space(8.0);
    ui.label(
        RichText::new("NAVIGATION & TARGETING")
            .color(theme::BONE_MUTED)
            .small()
            .strong(),
    );
    let spd_line = if (s.max_velocity - s.cold_velocity).abs() > 1.0 {
        format!(
            "Speed: {:.0} m/s ({:.0}) · Align: {:.2} s · Warp: {:.2} AU/s",
            s.max_velocity, s.cold_velocity, s.align_time_s, s.warp_speed
        )
    } else {
        format!(
            "Speed: {:.0} m/s · Align: {:.2} s · Warp: {:.2} AU/s",
            s.max_velocity, s.align_time_s, s.warp_speed
        )
    };
    ui.label(RichText::new(spd_line).small());
    ui.label(
        RichText::new(format!(
            "Sig: {:.0} m · Lock: {:.1} km ({}x) · Scan: {:.0} mm",
            s.sig_radius, s.lock_range_km, s.max_locked_targets, s.scan_resolution
        ))
        .color(theme::BONE_MUTED)
        .small(),
    );

    if s.warnings.is_empty() {
        ui.label(
            RichText::new(format!(
                "Fit legal · Free: {:.1} tf CPU / {:.1} MW PG",
                (s.cpu_max - s.cpu_used).max(0.0),
                (s.pg_max - s.pg_used).max(0.0)
            ))
            .color(theme::STATUS_ONLINE)
            .small(),
        );
    } else {
        for w in &s.warnings {
            ui.label(
                RichText::new(format!("⚠ {}", w))
                    .color(theme::CARTEL_ALERT)
                    .small(),
            );
        }
    }
}

fn show_right_eft_and_library(ui: &mut egui::Ui, state: &mut FittingTabState) {
    ui.add_space(8.0);
    ui.label(
        RichText::new("IMPLANTS / BOOSTERS / WEATHER")
            .color(theme::BONE_MUTED)
            .small()
            .strong(),
    );
    let implants = [
        "None",
        "High-grade Amulet",
        "High-grade Nirvana",
        "High-grade Crystal",
        "High-grade Asklepian",
        "High-grade Snake",
        "High-grade Nomad",
    ];
    egui::ComboBox::from_id_salt("fit_implants_cb")
        .selected_text(&state.fit.implant_set)
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for imp in implants {
                if ui
                    .selectable_label(state.fit.implant_set == imp, imp)
                    .clicked()
                {
                    state.fit.implant_set = imp.to_string();
                    state.stats = calculate_fit_stats(&state.fit);
                }
            }
        });
    let boosters = [
        "None",
        "Blue Pill (Improved)",
        "Exile (Improved)",
        "Drop (Improved)",
        "Quafe Zero",
    ];
    egui::ComboBox::from_id_salt("fit_booster_cb")
        .selected_text(format!("Booster: {}", state.fit.booster))
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for b in boosters {
                if ui.selectable_label(state.fit.booster == b, b).clicked() {
                    state.fit.booster = b.to_string();
                    state.stats = calculate_fit_stats(&state.fit);
                }
            }
        });
    let weathers = [
        "None",
        "Wolf-Rayet",
        "Pulsar",
        "Magnetar",
        "Black Hole",
        "Cataclysmic Variable",
        "Red Giant",
    ];
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("fit_weather_cb")
            .selected_text(format!("Weather: {}", state.fit.weather_effect))
            .width((ui.available_width() - 62.0).max(120.0))
            .show_ui(ui, |ui| {
                for w in weathers {
                    if ui
                        .selectable_label(state.fit.weather_effect == w, w)
                        .clicked()
                    {
                        state.fit.weather_effect = w.to_string();
                        state.stats = calculate_fit_stats(&state.fit);
                    }
                }
            });
        egui::ComboBox::from_id_salt("fit_weather_cls_cb")
            .selected_text(&state.fit.weather_class)
            .width(54.0)
            .show_ui(ui, |ui| {
                for cls in ["C1", "C2", "C3", "C4", "C5", "C6"] {
                    if ui
                        .selectable_label(state.fit.weather_class == cls, cls)
                        .clicked()
                    {
                        state.fit.weather_class = cls.to_string();
                        state.stats = calculate_fit_stats(&state.fit);
                    }
                }
            });
    });

    ui.add_space(8.0);
    ui.label(
        RichText::new("EFT IMPORT / EXPORT")
            .color(theme::BONE_MUTED)
            .small()
            .strong(),
    );
    ui.add(
        egui::TextEdit::multiline(&mut state.eft_input)
            .desired_width(f32::INFINITY)
            .desired_rows(4)
            .code_editor(),
    );
    ui.horizontal(|ui| {
        let bw = (ui.available_width() - 12.0) * 0.25;
        if ui
            .add_sized(egui::vec2(bw, 26.0), theme::crimson_button("Import"))
            .clicked()
        {
            let txt = state.eft_input.clone();
            state.load_eft(&txt);
        }
        if ui
            .add_sized(egui::vec2(bw, 26.0), theme::slate_button("Export"))
            .clicked()
        {
            let exp = export_eft(&state.fit);
            state.eft_input = exp.clone();
            ui.ctx().copy_text(exp);
        }
        if ui
            .add_sized(egui::vec2(bw, 26.0), theme::slate_button("Open .txt"))
            .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("EFT Text", &["txt", "eft"])
                .pick_file()
            && let Ok(txt) = std::fs::read_to_string(&path)
        {
            state.load_eft(&txt);
        }
        if ui
            .add_sized(egui::vec2(bw, 26.0), theme::slate_button("Save .txt"))
            .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("EFT Text", &["txt"])
                .set_file_name(format!("{}.txt", state.fit.hull))
                .save_file()
        {
            let _ = std::fs::write(&path, export_eft(&state.fit));
        }
    });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("Est. Cost: {}", theme::format_isk(state.est_isk)))
                .color(theme::HUD_AMBER)
                .strong()
                .small(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button("Pin A/B")
                .on_hover_text("Pin current fit as A/B comparison baseline")
                .clicked()
            {
                let label = format!("{} - {}", state.fit.hull, state.fit.fit_name);
                state.compare_baseline = Some((label, state.stats.clone(), state.est_isk));
            }
            if state.compare_baseline.is_some() && ui.small_button("Clear A/B").clicked() {
                state.compare_baseline = None;
            }
        });
    });

    if let Some((ref b_name, ref b_stats, b_isk)) = state.compare_baseline {
        let d_ehp = state.stats.total_ehp - b_stats.total_ehp;
        let d_dps = state.stats.total_dps - b_stats.total_dps;
        let d_spd = state.stats.max_velocity - b_stats.max_velocity;
        let d_isk = state.est_isk - b_isk;
        ui.label(
            RichText::new(format!("Δ vs {}", b_name))
                .color(theme::HUD_CYAN)
                .small()
                .strong(),
        );
        ui.label(
            RichText::new(format!(
                "EHP: {:+.0} | DPS: {:+.1} | Spd: {:+.0} m/s | Cost: {}{}",
                d_ehp,
                d_dps,
                d_spd,
                if d_isk >= 0.0 { "+" } else { "-" },
                theme::format_isk(d_isk.abs())
            ))
            .color(theme::BONE_IVORY)
            .small(),
        );
    }

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("SAVED FITS LIBRARY")
                .color(theme::BONE_MUTED)
                .small()
                .strong(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("💾 Save Fit").clicked() && !state.fit.hull.is_empty() {
                let entry = SavedFitEntry {
                    name: if state.fit.fit_name.is_empty() {
                        format!("{} Fit", state.fit.hull)
                    } else {
                        state.fit.fit_name.clone()
                    },
                    hull: state.fit.hull.clone(),
                    eft: export_eft(&state.fit),
                };
                state
                    .saved_fits
                    .retain(|f| !(f.hull == entry.hull && f.name == entry.name));
                state.saved_fits.insert(0, entry);
                persist_saved_fits(&state.saved_fits);
            }
        });
    });
    let mut load_eft_idx: Option<usize> = None;
    let mut del_fit_idx: Option<usize> = None;
    for (idx, sf) in state.saved_fits.iter().enumerate() {
        ui.horizontal(|ui| {
            if ui
                .selectable_label(false, format!("[{}] {}", sf.hull, sf.name))
                .clicked()
            {
                load_eft_idx = Some(idx);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("×").clicked() {
                    del_fit_idx = Some(idx);
                }
            });
        });
    }
    if let Some(idx) = load_eft_idx {
        let eft = state.saved_fits[idx].eft.clone();
        state.load_eft(&eft);
    }
    if let Some(idx) = del_fit_idx {
        state.saved_fits.remove(idx);
        persist_saved_fits(&state.saved_fits);
    }
}

fn show_center_racks_and_defense(ui: &mut egui::Ui, state: &mut FittingTabState) {
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show_inside(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("fit_center_scroll")
                .show(ui, |ui| {
                    let (mh, mm, ml, mr, ms) = (
                        state.stats.high_slots_max,
                        state.stats.med_slots_max,
                        state.stats.low_slots_max,
                        state.stats.rig_slots_max,
                        state.stats.sub_slots_max,
                    );

                    theme::well_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let mut changed = false;
                        let mut fit_selected_now = false;
                        let mod_summaries = state.stats.modules.clone();
                        if mh > 0 || !state.fit.high_slots.is_empty() {
                            let (c, e) = slot_rack_row(
                                ui,
                                SlotRackSpec {
                                    label: "HIGH",
                                    accent: theme::CARTEL_VERMILION,
                                    max_slots: mh,
                                },
                                &mut state.fit.high_slots,
                                &mod_summaries,
                                &mut state.cached_charges,
                            );
                            changed |= c;
                            fit_selected_now |= e;
                        }
                        if mm > 0 || !state.fit.med_slots.is_empty() {
                            let (c, e) = slot_rack_row(
                                ui,
                                SlotRackSpec {
                                    label: "MED",
                                    accent: theme::HUD_CYAN,
                                    max_slots: mm,
                                },
                                &mut state.fit.med_slots,
                                &mod_summaries,
                                &mut state.cached_charges,
                            );
                            changed |= c;
                            fit_selected_now |= e;
                        }
                        if ml > 0 || !state.fit.low_slots.is_empty() {
                            let (c, e) = slot_rack_row(
                                ui,
                                SlotRackSpec {
                                    label: "LOW",
                                    accent: theme::HUD_AMBER,
                                    max_slots: ml,
                                },
                                &mut state.fit.low_slots,
                                &mod_summaries,
                                &mut state.cached_charges,
                            );
                            changed |= c;
                            fit_selected_now |= e;
                        }
                        if mr > 0 || !state.fit.rig_slots.is_empty() {
                            let (c, e) = slot_rack_row(
                                ui,
                                SlotRackSpec {
                                    label: "RIG",
                                    accent: theme::STATUS_ONLINE,
                                    max_slots: mr,
                                },
                                &mut state.fit.rig_slots,
                                &mod_summaries,
                                &mut state.cached_charges,
                            );
                            changed |= c;
                            fit_selected_now |= e;
                        }
                        if ms > 0 || !state.fit.sub_slots.is_empty() {
                            let (c, e) = slot_rack_row(
                                ui,
                                SlotRackSpec {
                                    label: "SUB",
                                    accent: Color32::from_rgb(176, 140, 212),
                                    max_slots: ms,
                                },
                                &mut state.fit.sub_slots,
                                &mod_summaries,
                                &mut state.cached_charges,
                            );
                            changed |= c;
                            fit_selected_now |= e;
                        }
                        if changed {
                            state.sync_from_fit();
                        }
                        if fit_selected_now && let Some(sel_mod) = state.selected_module.clone() {
                            state.fit_module_by_name(&sel_mod);
                        }
                    });

                    let s = &state.stats;
                    theme::card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("STRUCTURE")
                                .color(theme::BONE_MUTED)
                                .small()
                                .strong(),
                        );
                        let max_hp = s.shield_hp.max(s.armor_hp).max(s.hull_hp).max(1.0);
                        for (lbl, hp, col) in [
                            ("Shield", s.shield_hp, theme::SHIELD_BLUE),
                            ("Armor", s.armor_hp, theme::ARMOR_ORANGE),
                            ("Hull", s.hull_hp, theme::HULL_GRAY),
                        ] {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("{:<7}", lbl)).small());
                                ui.add(
                                    ProgressBar::new((hp / max_hp) as f32)
                                        .desired_width((ui.available_width() - 68.0).max(80.0))
                                        .desired_height(8.0)
                                        .fill(col),
                                );
                                ui.label(RichText::new(format!("{:.0}", hp)).small());
                            });
                        }

                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!(
                                "Omni EHP: {:.0}   (Lowest: {:.0})",
                                s.total_ehp, s.lowest_ehp
                            ))
                            .color(theme::BONE_WHITE)
                            .strong(),
                        );

                        egui::Grid::new("fit_resist_matrix")
                            .striped(true)
                            .min_col_width(64.0)
                            .show(ui, |ui| {
                                ui.label("");
                                ui.label(
                                    RichText::new("EM").color(theme::HUD_CYAN).strong().small(),
                                );
                                ui.label(
                                    RichText::new("THM")
                                        .color(theme::CARTEL_ALERT)
                                        .strong()
                                        .small(),
                                );
                                ui.label(
                                    RichText::new("KIN")
                                        .color(theme::HULL_GRAY)
                                        .strong()
                                        .small(),
                                );
                                ui.label(
                                    RichText::new("EXP")
                                        .color(theme::HUD_AMBER)
                                        .strong()
                                        .small(),
                                );
                                ui.end_row();

                                let resist_col = |v: f64| -> Color32 {
                                    let pct = v * 100.0;
                                    if pct >= 75.0 {
                                        theme::STATUS_ONLINE
                                    } else if pct >= 50.0 {
                                        theme::HUD_AMBER
                                    } else {
                                        theme::CARTEL_ALERT
                                    }
                                };
                                for (name, col, r) in [
                                    ("SHIELD", theme::SHIELD_BLUE, &s.shield_resists),
                                    ("ARMOR", theme::ARMOR_ORANGE, &s.armor_resists),
                                    ("HULL", theme::HULL_GRAY, &s.hull_resists),
                                ] {
                                    ui.label(RichText::new(name).color(col).strong().small());
                                    ui.label(
                                        RichText::new(format!("{:.0}%", r.em * 100.0))
                                            .color(resist_col(r.em))
                                            .strong()
                                            .small(),
                                    );
                                    ui.label(
                                        RichText::new(format!("{:.0}%", r.thermal * 100.0))
                                            .color(resist_col(r.thermal))
                                            .strong()
                                            .small(),
                                    );
                                    ui.label(
                                        RichText::new(format!("{:.0}%", r.kinetic * 100.0))
                                            .color(resist_col(r.kinetic))
                                            .strong()
                                            .small(),
                                    );
                                    ui.label(
                                        RichText::new(format!("{:.0}%", r.explosive * 100.0))
                                            .color(resist_col(r.explosive))
                                            .strong()
                                            .small(),
                                    );
                                    ui.end_row();
                                }
                            });
                    });

                    show_drone_and_cargo_bay(ui, state);
                });
        });
}

fn show_drone_and_cargo_bay(ui: &mut egui::Ui, state: &mut FittingTabState) {
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.columns(2, |cols| {
            cols[0].horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.drone_input)
                        .desired_width((ui.available_width() - 80.0).max(100.0))
                        .hint_text("Add drone (e.g. Valkyrie II x5)"),
                );
                if ui.add(theme::slate_button("+ Drone")).clicked()
                    && !state.drone_input.trim().is_empty()
                {
                    let line = state.drone_input.trim();
                    let (name, qty) = if let Some((n, q)) = line.rsplit_once(" x") {
                        (
                            n.trim().to_string(),
                            q.trim().parse::<usize>().unwrap_or(1).max(1),
                        )
                    } else {
                        (line.to_string(), 1)
                    };
                    state
                        .fit
                        .drones
                        .push(crate::subsystems::fitting::DroneStack { name, qty });
                    state.drone_input.clear();
                    state.sync_from_fit();
                }
            });
            let mut del_drone: Option<usize> = None;
            for (idx, d) in state.fit.drones.iter().enumerate() {
                cols[0].horizontal(|ui| {
                    ui.label(RichText::new(format!("{} x{}", d.name, d.qty)).small());
                    if ui.small_button("×").clicked() {
                        del_drone = Some(idx);
                    }
                });
            }
            if let Some(idx) = del_drone {
                state.fit.drones.remove(idx);
                state.sync_from_fit();
            }

            cols[1].horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.cargo_input)
                        .desired_width((ui.available_width() - 80.0).max(100.0))
                        .hint_text("Add cargo (e.g. Hail M x2000)"),
                );
                if ui.add(theme::slate_button("+ Cargo")).clicked()
                    && !state.cargo_input.trim().is_empty()
                {
                    let line = state.cargo_input.trim();
                    let (name, qty) = if let Some((n, q)) = line.rsplit_once(" x") {
                        (
                            n.trim().to_string(),
                            q.trim().parse::<usize>().unwrap_or(1).max(1),
                        )
                    } else {
                        (line.to_string(), 1)
                    };
                    state.fit.cargo.push((name, qty));
                    state.cargo_input.clear();
                    state.sync_from_fit();
                }
            });
            let mut del_cargo: Option<usize> = None;
            for (idx, (c, q)) in state.fit.cargo.iter().enumerate() {
                cols[1].horizontal(|ui| {
                    ui.label(RichText::new(format!("{} x{}", c, q)).small());
                    if ui.small_button("×").clicked() {
                        del_cargo = Some(idx);
                    }
                });
            }
            if let Some(idx) = del_cargo {
                state.fit.cargo.remove(idx);
                state.sync_from_fit();
            }
        });
    });
}

fn show_limit_alert_modal(ctx: &egui::Context, state: &mut FittingTabState) {
    let Some(alert_msg) = state.fitting_alert.clone() else {
        return;
    };
    let mut open = true;
    let mut dismiss = false;
    egui::Window::new("⚠ Fitting Limit Reached")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .default_width(360.0)
        .show(ctx, |ui| {
            ui.add_space(4.0);
            ui.label(
                RichText::new(&alert_msg)
                    .color(theme::CARTEL_ALERT)
                    .strong(),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Unfit an existing module or choose a different hull to free slots/hardpoints.",
                )
                .color(theme::BONE_MUTED)
                .small(),
            );
            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_sized(egui::vec2(84.0, 26.0), theme::crimson_button("OK"))
                    .clicked()
                {
                    dismiss = true;
                }
            });
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Enter)) {
        dismiss = true;
    }
    if !open || dismiss {
        state.fitting_alert = None;
    }
}

pub fn show(ui: &mut egui::Ui, state: &mut FittingTabState) {
    state.ensure_initialized();
    show_header(ui, state);

    let avail_w = ui.available_width();
    let left_w = (avail_w * 0.24).clamp(210.0, 280.0);
    let right_w = (avail_w * 0.29).clamp(250.0, 340.0);

    show_left_browser(ui, state, left_w);

    egui::SidePanel::right("fit_right_telemetry")
        .resizable(false)
        .exact_width(right_w)
        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
            left: 8,
            right: 0,
            top: 0,
            bottom: 0,
        }))
        .show_inside(ui, |ui| {
            theme::card_frame().show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                ScrollArea::vertical()
                    .id_salt("fit_right_scroll")
                    .show(ui, |ui| {
                        show_right_telemetry_stats(ui, state);
                        show_right_eft_and_library(ui, state);
                    });
            });
        });

    show_center_racks_and_defense(ui, state);
    show_limit_alert_modal(ui.ctx(), state);
}
