// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 8: Fitting Lab & CCP SDE Dogma Engine (3-column layout)

use crate::core::eve_data::{CanonicalModule, eve_data, module_description};
use crate::core::fast_hash::FxHashMap;
use crate::subsystems::dogma_engine::{ModuleDogmaSummary, dogma_sde};
use crate::subsystems::fitting::{
    FitStats, FittedModule, ShipFit, calculate_fit_stats, export_eft, parse_eft,
    validate_module_addition,
};
use crate::ui::theme;
use crossbeam_channel::{Receiver, bounded};
use egui::{Color32, ProgressBar, RichText, ScrollArea, Stroke};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Write as _;
use std::path::PathBuf;
use std::thread;

const MAX_CACHED_CHARGE_ENTRIES: usize = 128;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedFitEntry {
    pub name: String,
    pub hull: String,
    pub eft: String,
}

fn saved_fits_path() -> PathBuf {
    crate::core::paths::config_dir().join("aura_saved_fits.json")
}

fn load_saved_fits() -> Vec<SavedFitEntry> {
    if let Ok(text) = std::fs::read_to_string(saved_fits_path())
        && let Ok(list) = serde_json::from_str::<Vec<SavedFitEntry>>(&text)
    {
        return list;
    }
    Vec::new()
}

fn write_file_atomic(path: &PathBuf, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        return Err(format!(
            "Failed to create directory {}: {}",
            parent.display(),
            e
        ));
    }
    let mut tmp_name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "aura_saved_fits.json".into());
    tmp_name.push(".tmp");
    let tmp_path = path.with_file_name(tmp_name);

    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp_path)?;
        f.write_all(content.as_bytes())?;
        f.flush()?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("Failed to write {}: {}", path.display(), e));
    }
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        if cfg!(windows) {
            let _ = std::fs::remove_file(path);
            if let Err(e2) = std::fs::rename(&tmp_path, path) {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(format!("Failed to replace {}: {}", path.display(), e2));
            }
        } else {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("Failed to save {}: {}", path.display(), e));
        }
    }
    Ok(())
}

fn sanitize_export_filename(hull: &str) -> String {
    let mut clean: String = hull
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = clean.trim().to_string();
    clean.clear();
    if trimmed.is_empty() {
        "fit".to_string()
    } else {
        trimmed
    }
}

#[inline]
fn finite_ratio(num: f64, den: f64) -> f32 {
    if !num.is_finite() || !den.is_finite() || den <= 0.0 {
        return 0.0;
    }
    ((num / den) as f32).clamp(0.0, 1.0)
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

struct CachedModuleMeta {
    name: &'static str,
    info: &'static CanonicalModule,
    name_lower: String,
    cat_lower: String,
}

enum FitFileOpResult {
    OpenedEft { text: String, path_display: String },
    SavedEft(String),
    SavedLibrary,
    Error(String),
    Cancelled,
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
    cached_charges: FxHashMap<String, Vec<String>>,
    initialized: bool,
    all_ships: Vec<(&'static str, String)>,
    all_modules: Vec<CachedModuleMeta>,
    ship_list: Vec<usize>,
    last_ship_search: Option<String>,
    module_list: Vec<usize>,
    last_mod_search: Option<String>,
    last_slot_filter: Option<String>,
    file_op_rx: Option<Receiver<FitFileOpResult>>,
    file_op_in_flight: bool,
    file_status_msg: String,
    file_status_is_error: bool,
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
            cached_charges: FxHashMap::default(),
            initialized: false,
            all_ships: Vec::new(),
            all_modules: Vec::new(),
            ship_list: Vec::new(),
            last_ship_search: None,
            module_list: Vec::new(),
            last_mod_search: None,
            last_slot_filter: None,
            file_op_rx: None,
            file_op_in_flight: false,
            file_status_msg: String::new(),
            file_status_is_error: false,
        }
    }
}

impl FittingTabState {
    fn populate_master_indices(&mut self) {
        if !self.all_ships.is_empty() && !self.all_modules.is_empty() {
            return;
        }
        let data = eve_data();
        self.all_ships = data
            .ships
            .ship_database
            .keys()
            .map(|k| (k.as_str(), k.to_ascii_lowercase()))
            .collect();
        self.all_ships.sort_by(|a, b| a.0.cmp(b.0));

        self.all_modules = data
            .modules
            .canonical_modules
            .iter()
            .map(|(name, info)| CachedModuleMeta {
                name: name.as_str(),
                info,
                name_lower: name.to_ascii_lowercase(),
                cat_lower: info.category.to_ascii_lowercase(),
            })
            .collect();
        self.all_modules.sort_by(|a, b| a.name.cmp(b.name));
    }

    pub fn ensure_initialized(&mut self) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        self.populate_master_indices();
        self.saved_fits = load_saved_fits();
        self.fit = parse_eft(DEFAULT_SAMPLE_FIT);
        self.ship_search = self.fit.hull.clone();
        self.stats = calculate_fit_stats(&self.fit);
        self.est_isk = estimate_fit_isk(&self.fit);
    }

    pub fn load_eft(&mut self, eft: &str) {
        if !self.initialized {
            self.initialized = true;
            self.populate_master_indices();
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

    fn ensure_ship_list_cached(&mut self) {
        if self.last_ship_search.as_deref() == Some(self.ship_search.as_str()) {
            return;
        }
        self.last_ship_search = Some(self.ship_search.clone());
        let ship_q = self.ship_search.trim().to_ascii_lowercase();
        self.ship_list.clear();
        for (idx, (_, lower)) in self.all_ships.iter().enumerate() {
            if ship_q.is_empty() || lower.contains(&ship_q) {
                self.ship_list.push(idx);
            }
        }
    }

    fn ensure_module_list_cached(&mut self) {
        if self.last_mod_search.as_deref() == Some(self.module_search.as_str())
            && self.last_slot_filter.as_deref() == Some(self.slot_filter.as_str())
        {
            return;
        }
        self.last_mod_search = Some(self.module_search.clone());
        self.last_slot_filter = Some(self.slot_filter.clone());
        let q = self.module_search.trim().to_ascii_lowercase();
        let all_slots = self.slot_filter == "All slots";
        self.module_list.clear();
        for (idx, m) in self.all_modules.iter().enumerate() {
            let slot_ok = all_slots || m.info.slot.eq_ignore_ascii_case(&self.slot_filter);
            let q_ok = q.is_empty() || m.name_lower.contains(&q) || m.cat_lower.contains(&q);
            if slot_ok && q_ok {
                self.module_list.push(idx);
            }
        }
    }

    fn poll_file_op(&mut self) {
        let Some(ref rx) = self.file_op_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(FitFileOpResult::OpenedEft { text, path_display }) => {
                self.load_eft(&text);
                self.file_status_msg = format!("Loaded {}", path_display);
                self.file_status_is_error = false;
                self.file_op_rx = None;
                self.file_op_in_flight = false;
            }
            Ok(FitFileOpResult::SavedEft(path_display)) => {
                self.file_status_msg = format!("Saved {}", path_display);
                self.file_status_is_error = false;
                self.file_op_rx = None;
                self.file_op_in_flight = false;
            }
            Ok(FitFileOpResult::SavedLibrary) => {
                self.file_status_msg.clear();
                self.file_status_is_error = false;
                self.file_op_rx = None;
                self.file_op_in_flight = false;
            }
            Ok(FitFileOpResult::Error(err)) => {
                self.file_status_msg = err;
                self.file_status_is_error = true;
                self.file_op_rx = None;
                self.file_op_in_flight = false;
            }
            Ok(FitFileOpResult::Cancelled) | Err(crossbeam_channel::TryRecvError::Disconnected) => {
                self.file_op_rx = None;
                self.file_op_in_flight = false;
            }
            Err(crossbeam_channel::TryRecvError::Empty) => {}
        }
    }

    fn persist_saved_fits_async(&mut self, ctx: egui::Context) {
        let snapshot = self.saved_fits.clone();
        let (tx, rx) = bounded(1);
        self.file_op_rx = Some(rx);
        self.file_op_in_flight = true;
        thread::spawn(move || {
            let res = match serde_json::to_string_pretty(&snapshot) {
                Ok(json) => match write_file_atomic(&saved_fits_path(), &json) {
                    Ok(()) => FitFileOpResult::SavedLibrary,
                    Err(e) => FitFileOpResult::Error(e),
                },
                Err(e) => FitFileOpResult::Error(format!("Failed to serialize saved fits: {}", e)),
            };
            let _ = tx.try_send(res);
            ctx.request_repaint();
        });
    }
}

fn spawn_open_eft_dialog(ctx: egui::Context, state: &mut FittingTabState) {
    if state.file_op_in_flight {
        return;
    }
    let (tx, rx) = bounded(1);
    state.file_op_rx = Some(rx);
    state.file_op_in_flight = true;
    thread::spawn(move || {
        let res = match rfd::FileDialog::new()
            .add_filter("EFT Text", &["txt", "eft"])
            .pick_file()
        {
            Some(path) => match std::fs::read_to_string(&path) {
                Ok(text) => FitFileOpResult::OpenedEft {
                    text,
                    path_display: path.display().to_string(),
                },
                Err(e) => {
                    FitFileOpResult::Error(format!("Failed to read {}: {}", path.display(), e))
                }
            },
            None => FitFileOpResult::Cancelled,
        };
        let _ = tx.try_send(res);
        ctx.request_repaint();
    });
}

fn spawn_save_eft_dialog(ctx: egui::Context, state: &mut FittingTabState) {
    if state.file_op_in_flight {
        return;
    }
    let eft_text = export_eft(&state.fit);
    let default_name = format!("{}.txt", sanitize_export_filename(&state.fit.hull));
    let (tx, rx) = bounded(1);
    state.file_op_rx = Some(rx);
    state.file_op_in_flight = true;
    thread::spawn(move || {
        let res = match rfd::FileDialog::new()
            .add_filter("EFT Text", &["txt"])
            .set_file_name(default_name)
            .save_file()
        {
            Some(path) => match write_file_atomic(&path, &eft_text) {
                Ok(()) => FitFileOpResult::SavedEft(path.display().to_string()),
                Err(e) => FitFileOpResult::Error(e),
            },
            None => FitFileOpResult::Cancelled,
        };
        let _ = tx.try_send(res);
        ctx.request_repaint();
    });
}

fn get_or_insert_charges<'a>(
    cached_charges: &'a mut FxHashMap<String, Vec<String>>,
    mod_name: &str,
) -> &'a [String] {
    if !cached_charges.contains_key(mod_name) {
        if cached_charges.len() >= MAX_CACHED_CHARGE_ENTRIES
            && let Some(evict_key) = cached_charges.keys().next().cloned()
        {
            cached_charges.remove(&evict_key);
        }
        let list = dogma_sde().compatible_charges(mod_name);
        cached_charges.insert(mod_name.to_string(), list);
    }
    cached_charges
        .get(mod_name)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn find_slot_summary<'a>(
    mod_summaries: &'a [ModuleDogmaSummary],
    rack_offset: usize,
    slot_idx: usize,
    total_fitted_mods: usize,
    mod_name: &str,
) -> Option<&'a ModuleDogmaSummary> {
    if mod_summaries.len() == total_fitted_mods {
        return mod_summaries.get(rack_offset + slot_idx);
    }
    mod_summaries
        .get(rack_offset + slot_idx)
        .filter(|ms| ms.name == mod_name)
        .or_else(|| mod_summaries.iter().find(|ms| ms.name == mod_name))
}

struct SlotRackSpec<'a> {
    label: &'a str,
    accent: Color32,
    max_slots: usize,
    rack_offset: usize,
    total_fitted_mods: usize,
}

fn slot_rack_row(
    ui: &mut egui::Ui,
    spec: SlotRackSpec<'_>,
    slots: &mut Vec<FittedModule>,
    mod_summaries: &[ModuleDogmaSummary],
    cached_charges: &mut FxHashMap<String, Vec<String>>,
) -> (bool, bool) {
    let SlotRackSpec {
        label,
        accent,
        max_slots,
        rack_offset,
        total_fitted_mods,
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
                let ms_opt =
                    find_slot_summary(mod_summaries, rack_offset, i, total_fitted_mods, &m.name);
                let resp = resp.on_hover_ui(|ui| {
                    ui.label(RichText::new(&m.name).strong());
                    if let Some(ref c) = m.charge {
                        ui.label(format!("Charge: {}", c));
                    }
                    if let Some(ms) = ms_opt {
                        ui.label(format!(
                            "CPU: {:.1} tf · PG: {:.1} MW · Cal: {:.0} · Cap: {:.1} GJ",
                            ms.cpu, ms.pg, ms.cal, ms.cap_need
                        ));
                        if ms.optimal_km > 0.0 || ms.falloff_km > 0.0 {
                            ui.label(format!(
                                "Optimal: {:.1} km + {:.1} km · Track: {:.3}",
                                ms.optimal_km, ms.falloff_km, ms.tracking
                            ));
                        } else if ms.missile_range_km > 0.0 {
                            ui.label(format!("Missile Range: {:.1} km", ms.missile_range_km));
                        }
                        if ms.dps > 0.0 {
                            ui.label(format!("DPS: {:.1} · Volley: {:.0}", ms.dps, ms.volley));
                        }
                    }
                    if !m.online {
                        ui.label("State: OFFLINE");
                    } else if m.overheated {
                        ui.label("State: OVERHEATED");
                    } else if m.inactive_online {
                        ui.label("State: ONLINE (INACTIVE)");
                    }
                    ui.label(
                        RichText::new("(Click to unfit · Right-click for charges & state)")
                            .color(theme::BONE_MUTED)
                            .small(),
                    );
                });
                if resp.clicked() {
                    remove_idx = Some(i);
                }
                let mod_name_clone = m.name.clone();
                let is_online = m.online;
                let is_inactive = m.inactive_online;
                let is_oh = m.overheated;
                let has_chg = m.charge.is_some();
                resp.context_menu(|ui| {
                    let charges = get_or_insert_charges(cached_charges, &mod_name_clone);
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
    if let Some(idx) = remove_idx
        && idx < slots.len()
    {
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
        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
            left: 0,
            right: 8,
            top: 0,
            bottom: 0,
        }))
        .show_inside(ui, |ui| {
            theme::card_frame().show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                ui.label(
                    RichText::new("SHIP")
                        .color(theme::BONE_MUTED)
                        .small()
                        .strong(),
                );
                let r_ship = ui.add(
                    egui::TextEdit::singleline(&mut state.ship_search)
                        .desired_width(f32::INFINITY)
                        .hint_text("Search hull (e.g. Cynabal, Loki)..."),
                );
                if r_ship.changed()
                    && let Some((canon, _)) = eve_data().lookup_ship(&state.ship_search)
                {
                    state.fit.hull = canon.to_string();
                    state.sync_from_fit();
                }

                state.ensure_ship_list_cached();
                let mut picked_hull: Option<&'static str> = None;
                egui::ComboBox::from_id_salt("fit_ship_selector_cb")
                    .selected_text(&state.fit.hull)
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        ScrollArea::vertical()
                            .id_salt("fit_ship_cb_scroll")
                            .max_height(260.0)
                            .show_rows(ui, 20.0, state.ship_list.len(), |ui, range| {
                                for idx in range {
                                    let Some(&ship_idx) = state.ship_list.get(idx) else {
                                        continue;
                                    };
                                    let Some(&(hull_name, _)) = state.all_ships.get(ship_idx)
                                    else {
                                        continue;
                                    };
                                    if ui
                                        .selectable_label(state.fit.hull == hull_name, hull_name)
                                        .clicked()
                                    {
                                        picked_hull = Some(hull_name);
                                    }
                                }
                            });
                    });
                if let Some(hull_name) = picked_hull {
                    state.fit.hull = hull_name.to_string();
                    state.ship_search = hull_name.to_string();
                    state.sync_from_fit();
                }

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
                ui.label(
                    RichText::new("MARKET / MODULES")
                        .color(theme::BONE_MUTED)
                        .small()
                        .strong(),
                );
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

                state.ensure_module_list_cached();
                let list_h = (ui.available_height() - 36.0).max(120.0);
                let mut double_clicked_mod: Option<&'static str> = None;
                let row_h = 34.0;
                theme::well_frame().show(ui, |ui| {
                    ui.set_min_size(egui::vec2(ui.available_width(), list_h));
                    ScrollArea::vertical()
                        .id_salt("fit_mod_list")
                        .max_height(list_h)
                        .show_rows(ui, row_h, state.module_list.len(), |ui, range| {
                            for idx in range {
                                let Some(&mod_idx) = state.module_list.get(idx) else {
                                    continue;
                                };
                                let Some(m) = state.all_modules.get(mod_idx) else {
                                    continue;
                                };
                                let sel = state.selected_module.as_deref() == Some(m.name);
                                let row_lbl = format!(
                                    "{}\n{} · CPU {:.0} · PG {:.0} · Cap {:.0}",
                                    m.name,
                                    m.info.slot,
                                    m.info.cpu,
                                    m.info.powergrid,
                                    m.info.cap_need
                                );
                                let resp = ui
                                    .add_sized(
                                        [ui.available_width(), row_h],
                                        egui::SelectableLabel::new(
                                            sel,
                                            RichText::new(row_lbl).small(),
                                        ),
                                    )
                                    .on_hover_ui(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "{} ({})",
                                                m.name, m.info.category
                                            ))
                                            .strong(),
                                        );
                                        ui.label(format!(
                                            "Slot: {} · CPU {:.1} tf · PG {:.1} MW · Cap {:.1} GJ",
                                            m.info.slot,
                                            m.info.cpu,
                                            m.info.powergrid,
                                            m.info.cap_need
                                        ));
                                        let desc = module_description(m.name);
                                        if !desc.is_empty() {
                                            ui.separator();
                                            ui.label(RichText::new(desc).small());
                                        }
                                    });
                                if resp.clicked() {
                                    state.selected_module = Some(m.name.to_string());
                                }
                                if resp.double_clicked() {
                                    double_clicked_mod = Some(m.name);
                                }
                            }
                        });
                });

                if let Some(m) = double_clicked_mod {
                    state.fit_module_by_name(m);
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
        let frac = finite_ratio(used, max.max(1.0));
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
        ui.add(ProgressBar::new(frac).desired_height(5.0));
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
        let secs = s
            .cap_lasts_seconds
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0) as u64;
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
            .add_enabled(
                !state.file_op_in_flight,
                theme::slate_button("Open .txt").min_size(egui::vec2(bw, 26.0)),
            )
            .clicked()
        {
            spawn_open_eft_dialog(ui.ctx().clone(), state);
        }
        if ui
            .add_enabled(
                !state.file_op_in_flight,
                theme::slate_button("Save .txt").min_size(egui::vec2(bw, 26.0)),
            )
            .clicked()
        {
            spawn_save_eft_dialog(ui.ctx().clone(), state);
        }
    });
    if !state.file_status_msg.is_empty() {
        let col = if state.file_status_is_error {
            theme::CARTEL_ALERT
        } else {
            theme::HUD_CYAN
        };
        ui.label(RichText::new(&state.file_status_msg).color(col).small());
    }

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
                state.persist_saved_fits_async(ui.ctx().clone());
            }
        });
    });

    let mut load_eft_idx: Option<usize> = None;
    let mut del_fit_idx: Option<usize> = None;
    ScrollArea::vertical()
        .id_salt("fit_saved_list")
        .max_height(140.0)
        .show_rows(ui, 22.0, state.saved_fits.len(), |ui, range| {
            for idx in range {
                let Some(sf) = state.saved_fits.get(idx) else {
                    continue;
                };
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
        });
    if let Some(idx) = load_eft_idx
        && let Some(sf) = state.saved_fits.get(idx)
    {
        let eft = sf.eft.clone();
        state.load_eft(&eft);
    }
    if let Some(idx) = del_fit_idx
        && idx < state.saved_fits.len()
    {
        state.saved_fits.remove(idx);
        state.persist_saved_fits_async(ui.ctx().clone());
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

                    let mut changed = false;
                    let mut fit_selected_now = false;
                    theme::well_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let FittingTabState {
                            fit,
                            stats,
                            cached_charges,
                            ..
                        } = state;
                        let low_len = fit.low_slots.len();
                        let med_len = fit.med_slots.len();
                        let high_len = fit.high_slots.len();
                        let rig_len = fit.rig_slots.len();
                        let sub_len = fit.sub_slots.len();
                        let total_fitted = low_len + med_len + high_len + rig_len + sub_len;
                        let mod_summaries = &stats.modules;

                        if mh > 0 || !fit.high_slots.is_empty() {
                            let (c, e) = slot_rack_row(
                                ui,
                                SlotRackSpec {
                                    label: "HIGH",
                                    accent: theme::CARTEL_VERMILION,
                                    max_slots: mh,
                                    rack_offset: low_len + med_len,
                                    total_fitted_mods: total_fitted,
                                },
                                &mut fit.high_slots,
                                mod_summaries,
                                cached_charges,
                            );
                            changed |= c;
                            fit_selected_now |= e;
                        }
                        if mm > 0 || !fit.med_slots.is_empty() {
                            let (c, e) = slot_rack_row(
                                ui,
                                SlotRackSpec {
                                    label: "MED",
                                    accent: theme::HUD_CYAN,
                                    max_slots: mm,
                                    rack_offset: low_len,
                                    total_fitted_mods: total_fitted,
                                },
                                &mut fit.med_slots,
                                mod_summaries,
                                cached_charges,
                            );
                            changed |= c;
                            fit_selected_now |= e;
                        }
                        if ml > 0 || !fit.low_slots.is_empty() {
                            let (c, e) = slot_rack_row(
                                ui,
                                SlotRackSpec {
                                    label: "LOW",
                                    accent: theme::HUD_AMBER,
                                    max_slots: ml,
                                    rack_offset: 0,
                                    total_fitted_mods: total_fitted,
                                },
                                &mut fit.low_slots,
                                mod_summaries,
                                cached_charges,
                            );
                            changed |= c;
                            fit_selected_now |= e;
                        }
                        if mr > 0 || !fit.rig_slots.is_empty() {
                            let (c, e) = slot_rack_row(
                                ui,
                                SlotRackSpec {
                                    label: "RIG",
                                    accent: theme::STATUS_ONLINE,
                                    max_slots: mr,
                                    rack_offset: low_len + med_len + high_len,
                                    total_fitted_mods: total_fitted,
                                },
                                &mut fit.rig_slots,
                                mod_summaries,
                                cached_charges,
                            );
                            changed |= c;
                            fit_selected_now |= e;
                        }
                        if ms > 0 || !fit.sub_slots.is_empty() {
                            let (c, e) = slot_rack_row(
                                ui,
                                SlotRackSpec {
                                    label: "SUB",
                                    accent: Color32::from_rgb(176, 140, 212),
                                    max_slots: ms,
                                    rack_offset: low_len + med_len + high_len + rig_len,
                                    total_fitted_mods: total_fitted,
                                },
                                &mut fit.sub_slots,
                                mod_summaries,
                                cached_charges,
                            );
                            changed |= c;
                            fit_selected_now |= e;
                        }
                    });
                    if changed {
                        state.sync_from_fit();
                    }
                    if fit_selected_now && let Some(sel_mod) = state.selected_module.clone() {
                        state.fit_module_by_name(&sel_mod);
                    }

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
                            let safe_hp = if hp.is_finite() { hp } else { 0.0 };
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("{:<7}", lbl)).small());
                                ui.add(
                                    ProgressBar::new(finite_ratio(safe_hp, max_hp))
                                        .desired_width((ui.available_width() - 68.0).max(80.0))
                                        .desired_height(8.0)
                                        .fill(col),
                                );
                                ui.label(RichText::new(format!("{:.0}", safe_hp)).small());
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
                            q.trim().parse::<usize>().unwrap_or(1).clamp(1, 10_000),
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
            ScrollArea::vertical()
                .id_salt("fit_drones_scroll")
                .max_height(120.0)
                .show_rows(&mut cols[0], 20.0, state.fit.drones.len(), |ui, range| {
                    for idx in range {
                        let Some(d) = state.fit.drones.get(idx) else {
                            continue;
                        };
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{} x{}", d.name, d.qty)).small());
                            if ui.small_button("×").clicked() {
                                del_drone = Some(idx);
                            }
                        });
                    }
                });
            if let Some(idx) = del_drone
                && idx < state.fit.drones.len()
            {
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
                            q.trim().parse::<usize>().unwrap_or(1).clamp(1, 1_000_000),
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
            ScrollArea::vertical()
                .id_salt("fit_cargo_scroll")
                .max_height(120.0)
                .show_rows(&mut cols[1], 20.0, state.fit.cargo.len(), |ui, range| {
                    for idx in range {
                        let Some((c, q)) = state.fit.cargo.get(idx) else {
                            continue;
                        };
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{} x{}", c, q)).small());
                            if ui.small_button("×").clicked() {
                                del_cargo = Some(idx);
                            }
                        });
                    }
                });
            if let Some(idx) = del_cargo
                && idx < state.fit.cargo.len()
            {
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
    state.poll_file_op();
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
