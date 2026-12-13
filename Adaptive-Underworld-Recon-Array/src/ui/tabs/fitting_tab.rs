// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================

//! Tab 8: Fitting Lab & CCP SDE Dogma Engine.
//!
//! Renders a 3-column ship-fitting workspace: a left hull and module browser, a
//! center slot-rack/defense/offense-&-tank/drone/cargo view, and a right telemetry,
//! implant, EFT import/export, A/B comparison, and saved-fits library sidebar.

use crate::core::eve_data::{CanonicalModule, eve_data, module_description};
use crate::core::fast_hash::FxHashMap;
use crate::subsystems::dogma_engine::{CAT_DRONE, ModuleDogmaSummary, dogma_sde};
use crate::subsystems::fitting::{
    FitStats, FittedModule, ShipFit, add_drone_stack, booster_slot, calculate_fit_stats,
    export_eft, parse_eft, standard_booster_options, validate_module_addition,
};
use crate::ui::theme;
use crossbeam_channel::{Receiver, bounded};
use egui::{Color32, ProgressBar, RichText, ScrollArea, Stroke};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::thread;

const MAX_CACHED_CHARGE_ENTRIES: usize = 128;

/// Persisted fit entry stored in the user's local saved-fits library.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedFitEntry {
    /// Display name of the saved fit.
    pub name: String,
    /// Ship hull name.
    pub hull: String,
    /// Full EFT-formatted fit block.
    pub eft: String,
}

/// Return the path to the local JSON file storing saved fits.
fn saved_fits_path() -> PathBuf {
    crate::core::paths::config_dir().join("aura_saved_fits.json")
}

/// Load the saved-fits library from disk, returning an empty list if absent or unreadable.
fn load_saved_fits() -> Vec<SavedFitEntry> {
    if let Ok(text) = std::fs::read_to_string(saved_fits_path())
        && let Ok(list) = serde_json::from_str::<Vec<SavedFitEntry>>(&text)
    {
        return list;
    }
    Vec::new()
}

/// Write `content` atomically to `path` via a sibling `.tmp` file and rename.
fn write_file_atomic(path: &Path, content: &str) -> Result<(), String> {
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

/// Sanitize a ship hull name into a filesystem-safe export stem.
fn sanitize_export_filename(hull: &str) -> String {
    let clean: String = hull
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
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        "fit".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Compute a clamped `[0.0, 1.0]` ratio, returning `0.0` for non-finite or non-positive inputs.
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

/// Pre-lowercased metadata entry for fast module search filtering.
struct CachedModuleMeta {
    name: &'static str,
    info: &'static CanonicalModule,
    name_lower: String,
    cat_lower: String,
}

/// Result delivered by background file-dialog and library-save worker threads.
enum FitFileOpResult {
    OpenedEft { text: String, path_display: String },
    SavedEft(String),
    SavedLibrary,
    Error(String),
    Cancelled,
}

/// Persistent UI state for the Fitting Lab tab.
pub struct FittingTabState {
    editing_eft: bool,
    compact_stats: bool,
    /// Editable EFT text block synchronized with `fit`.
    pub eft_input: String,
    /// Currently active ship fit.
    pub fit: ShipFit,
    /// Computed Dogma engine statistics for `fit`.
    pub stats: FitStats,
    /// Estimated offline ISK value of `fit`.
    pub est_isk: f64,
    /// Hull search filter string in the left browser.
    pub ship_search: String,
    /// Module search filter string in the left browser.
    pub module_search: String,
    /// Active slot filter (`"All slots"`, `"High"`, `"Med"`, `"Low"`, `"Rig"`, `"Subsystem"`).
    pub slot_filter: String,
    /// Currently highlighted module in the module browser.
    pub selected_module: Option<String>,
    /// Input buffer for adding drone stacks.
    pub drone_input: String,
    /// Filter text for the drone dropdown.
    pub drone_search: String,
    /// Quantity of drones to add.
    pub drone_qty: usize,
    /// Inline error message for invalid drone additions.
    pub drone_error: Option<String>,
    /// Input buffer for adding cargo stacks.
    pub cargo_input: String,
    /// Active fitting-limit warning message displayed in the modal dialog.
    pub fitting_alert: Option<String>,
    /// User's saved fits library loaded from disk.
    pub saved_fits: Vec<SavedFitEntry>,
    /// Optional pinned A/B comparison baseline `(label, stats, est_isk)`.
    pub compare_baseline: Option<(String, FitStats, f64)>,
    cached_charges: FxHashMap<String, Vec<String>>,
    initialized: bool,
    all_ships: Vec<(&'static str, String)>,
    all_modules: Vec<CachedModuleMeta>,
    ship_list: Vec<usize>,
    last_ship_search: Option<String>,
    all_drones: Vec<(&'static str, String)>,
    drone_list: Vec<usize>,
    last_drone_search: Option<String>,
    module_list: Vec<usize>,
    last_mod_search: Option<String>,
    last_slot_filter: Option<String>,
    file_op_rx: Option<Receiver<FitFileOpResult>>,
    file_op_in_flight: bool,
    file_status_msg: String,
    file_status_is_error: bool,
}

impl Default for FittingTabState {
    fn default() -> Self {
        Self {
            editing_eft: false,
            compact_stats: false,
            eft_input: String::new(),
            ship_search: String::new(),
            fit: ShipFit::default(),
            stats: FitStats::default(),
            est_isk: 0.0,
            module_search: String::new(),
            slot_filter: "All slots".to_string(),
            selected_module: None,
            drone_input: String::new(),
            drone_search: String::new(),
            drone_qty: 1,
            drone_error: None,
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
            all_drones: Vec::new(),
            drone_list: Vec::new(),
            last_drone_search: None,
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
    /// Populate sorted master ship and module search indices from static EVE data.
    fn populate_master_indices(&mut self) {
        if !self.all_ships.is_empty() && !self.all_modules.is_empty() && !self.all_drones.is_empty()
        {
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

        self.all_drones = dogma_sde()
            .types
            .iter()
            .filter(|t| t.category_id == CAT_DRONE)
            .map(|t| (t.name.as_str(), t.name.to_ascii_lowercase()))
            .collect();
        self.all_drones.sort_by(|a, b| a.0.cmp(b.0));
    }

    /// Lazily initialize indices and saved fits on first open.
    pub fn ensure_initialized(&mut self) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        self.populate_master_indices();
        self.saved_fits = load_saved_fits();
        self.stats = calculate_fit_stats(&self.fit);
        self.est_isk = estimate_fit_isk(&self.fit);
    }

    /// Parse and load an EFT fit block while preserving active skill/implant/weather modifiers.
    pub fn load_eft(&mut self, eft: &str) {
        if !self.initialized {
            self.initialized = true;
            self.populate_master_indices();
            self.saved_fits = load_saved_fits();
        }
        self.editing_eft = false;
        self.eft_input = eft.to_string();
        let skill_level = self.fit.skill_level;
        let impl_set = self.fit.implant_set.clone();
        let boosters = self.fit.boosters.clone();
        let weather = self.fit.weather_effect.clone();
        let wclass = self.fit.weather_class.clone();
        self.fit = parse_eft(eft);
        self.fit.skill_level = skill_level;
        self.fit.implant_set = impl_set;
        self.fit.boosters = boosters;
        self.fit.weather_effect = weather;
        self.fit.weather_class = wclass;
        self.ship_search = self.fit.hull.clone();
        self.drone_input.clear();
        self.drone_search.clear();
        self.drone_error = None;
        self.fitting_alert = None;
        self.stats = calculate_fit_stats(&self.fit);
        self.est_isk = estimate_fit_isk(&self.fit);
    }

    /// Re-export `eft_input` and recalculate Dogma stats and ISK cost from `self.fit`.
    pub fn sync_from_fit(&mut self) {
        self.eft_input = export_eft(&self.fit);
        self.stats = calculate_fit_stats(&self.fit);
        self.est_isk = estimate_fit_isk(&self.fit);
    }

    /// Validate and append a module by canonical name to its matching slot rack.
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

    /// Refresh the filtered ship index list when `ship_search` changes.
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

    /// Refresh the filtered drone index list when `drone_search` changes.
    fn ensure_drone_list_cached(&mut self) {
        if self.last_drone_search.as_deref() == Some(self.drone_search.as_str()) {
            return;
        }
        self.last_drone_search = Some(self.drone_search.clone());
        let drone_q = self.drone_search.trim().to_ascii_lowercase();
        self.drone_list.clear();
        for (idx, (_, lower)) in self.all_drones.iter().enumerate() {
            if drone_q.is_empty() || lower.contains(&drone_q) {
                self.drone_list.push(idx);
            }
        }
    }

    /// Refresh the filtered module index list when `module_search` or `slot_filter` changes.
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

    /// Poll any in-flight background file-dialog or library-persistence operation.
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

    /// Persist `self.saved_fits` to disk asynchronously on a background thread.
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

/// Spawn a background file-picker dialog to open an EFT `.txt`/`.eft` file.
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

/// Spawn a background save-file dialog to export the active fit as EFT `.txt`.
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

/// Look up compatible charges for `mod_name` using a bounded cache.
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

/// Locate the Dogma summary matching a slot's rack offset and module name.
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

/// Layout and index metadata describing a single slot rack row.
struct SlotRackSpec<'a> {
    label: &'a str,
    accent: Color32,
    max_slots: usize,
    rack_offset: usize,
    total_fitted_mods: usize,
}

/// Deferred mutations collected while rendering a slot rack row.
#[derive(Default)]
struct SlotRackActions {
    remove_idx: Option<usize>,
    set_charge: Option<(usize, Option<String>)>,
    toggle_online: Option<usize>,
    toggle_inactive: Option<usize>,
    toggle_overheat: Option<usize>,
}

/// Resolve `(fill, stroke)` colors for a slot button based on its online/overheat state.
fn slot_button_colors(mod_opt: Option<&FittedModule>, accent: Color32) -> (Color32, Color32) {
    match mod_opt {
        Some(m) if !m.online => (theme::VOID_PANEL, theme::GRAPHITE_LIGHT),
        Some(m) if m.overheated => (theme::CARTEL_CRIMSON_DIM, theme::CARTEL_ALERT),
        Some(m) if m.inactive_online => (theme::VOID_PANEL, theme::BONE_MUTED),
        Some(_) => (theme::VOID_ELEVATED, accent),
        None => (theme::VOID_PANEL, theme::GRAPHITE_LIGHT),
    }
}

/// Render the hover tooltip for a fitted module slot.
fn render_slot_hover_tooltip(
    ui: &mut egui::Ui,
    m: &FittedModule,
    ms_opt: Option<&ModuleDogmaSummary>,
) {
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
            .color(theme::BONE_IVORY)
            .small(),
    );
}

/// Render the right-click context menu for a fitted module slot.
fn render_slot_context_menu(
    ui: &mut egui::Ui,
    idx: usize,
    m: &FittedModule,
    cached_charges: &mut FxHashMap<String, Vec<String>>,
    actions: &mut SlotRackActions,
) {
    let charges = get_or_insert_charges(cached_charges, &m.name);
    if !charges.is_empty() {
        ui.menu_button("Load Charge / Ammo", |ui| {
            ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for c in charges.iter().take(60) {
                    if ui.button(c).clicked() {
                        actions.set_charge = Some((idx, Some(c.clone())));
                        ui.close_menu();
                    }
                }
            });
        });
        if m.charge.is_some() && ui.button("Unload Charge").clicked() {
            actions.set_charge = Some((idx, None));
            ui.close_menu();
        }
        ui.separator();
    }
    let oh_lbl = if m.overheated {
        "Stop Overheat"
    } else {
        "Overheat Module"
    };
    if ui.button(oh_lbl).clicked() {
        actions.toggle_overheat = Some(idx);
        ui.close_menu();
    }
    let act_lbl = if m.inactive_online {
        "Activate Module (Active)"
    } else {
        "Online (Inactive)"
    };
    if ui.button(act_lbl).clicked() {
        actions.toggle_inactive = Some(idx);
        ui.close_menu();
    }
    let on_lbl = if m.online {
        "Offline Module"
    } else {
        "Online Module"
    };
    if ui.button(on_lbl).clicked() {
        actions.toggle_online = Some(idx);
        ui.close_menu();
    }
    ui.separator();
    if ui.button("Remove Module").clicked() {
        actions.remove_idx = Some(idx);
        ui.close_menu();
    }
}

/// Apply deferred slot-rack mutations to `slots` and return whether anything changed.
fn apply_slot_rack_actions(slots: &mut Vec<FittedModule>, actions: SlotRackActions) -> bool {
    let mut changed = false;
    if let Some((idx, chg)) = actions.set_charge
        && let Some(m) = slots.get_mut(idx)
    {
        m.charge = chg;
        changed = true;
    }
    if let Some(idx) = actions.toggle_overheat
        && let Some(m) = slots.get_mut(idx)
    {
        m.overheated = !m.overheated;
        if m.overheated {
            m.online = true;
            m.inactive_online = false;
        }
        changed = true;
    }
    if let Some(idx) = actions.toggle_inactive
        && let Some(m) = slots.get_mut(idx)
    {
        m.inactive_online = !m.inactive_online;
        if m.inactive_online {
            m.online = true;
            m.overheated = false;
        }
        changed = true;
    }
    if let Some(idx) = actions.toggle_online
        && let Some(m) = slots.get_mut(idx)
    {
        m.online = !m.online;
        if !m.online {
            m.overheated = false;
            m.inactive_online = false;
        }
        changed = true;
    }
    if let Some(idx) = actions.remove_idx
        && idx < slots.len()
    {
        slots.remove(idx);
        changed = true;
    }
    changed
}

/// Render a single slot rack row (HIGH, MED, LOW, RIG, or SUB) and return `(changed, clicked_empty)`.
fn slot_rack_row(
    ui: &mut egui::Ui,
    spec: SlotRackSpec<'_>,
    slots: &mut Vec<FittedModule>,
    mod_summaries: &[ModuleDogmaSummary],
    cached_charges: &mut FxHashMap<String, Vec<String>>,
) -> (bool, bool) {
    let mut clicked_empty = false;
    let count = spec.max_slots.max(slots.len()).clamp(1, 8);
    let mut actions = SlotRackActions::default();

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!(
                "{}   {} / {}",
                spec.label,
                slots.len(),
                spec.max_slots
            ))
            .strong()
            .color(spec.accent),
        );
        if slots.len() < count
            && ui
                .small_button("+ Empty slot")
                .on_hover_text("Fit selected module")
                .clicked()
        {
            clicked_empty = true;
        }
    });
    for (i, m) in slots.iter().enumerate() {
        let (fill, stroke_col) = slot_button_colors(Some(m), spec.accent);
        let mut display = format!("{:02}    {}", i + 1, m.name);
        if let Some(charge) = &m.charge {
            display.push_str("   ·   ");
            display.push_str(charge);
        }
        let btn = egui::Button::new(RichText::new(display).color(theme::BONE_WHITE).size(13.5))
            .wrap()
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, stroke_col))
            .min_size(egui::vec2(ui.available_width(), theme::CONTROL_HEIGHT));
        let resp = ui.add(btn);

        let ms_opt = find_slot_summary(
            mod_summaries,
            spec.rack_offset,
            i,
            spec.total_fitted_mods,
            &m.name,
        );
        let resp = resp.on_hover_ui(|ui| render_slot_hover_tooltip(ui, m, ms_opt));
        if resp.clicked() {
            actions.remove_idx = Some(i);
        }
        resp.context_menu(|ui| {
            render_slot_context_menu(ui, i, m, cached_charges, &mut actions);
        });
    }
    let changed = apply_slot_rack_actions(slots, actions);
    (changed, clicked_empty)
}

/// Render the top header bar with hull title, fit name input, and skill-level selector.
fn show_header(ui: &mut egui::Ui, state: &mut FittingTabState) {
    let compact = ui.available_width() < 1120.;
    ui.horizontal(|ui| {
        if ui
            .add(theme::slate_button(if state.editing_eft {
                "Back to fit"
            } else {
                "EFT text"
            }))
            .clicked()
        {
            state.editing_eft = !state.editing_eft;
        }
        if state.editing_eft {
            ui.label("Paste or edit the fit, then select Import.");
            return;
        }
        if compact
            && ui
                .add(theme::slate_button(if state.compact_stats {
                    "Show modules"
                } else {
                    "Stats & library"
                }))
                .clicked()
        {
            state.compact_stats = !state.compact_stats;
        }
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
                        .desired_width(ui.available_width().clamp(80., 180.))
                        .hint_text(theme::placeholder("Custom Fit")),
                )
                .changed()
            {
                state.eft_input = export_eft(&state.fit);
            }
        });
    });
}

/// Render the ship search box, hull selector dropdown, and hardpoint summary.
fn show_ship_selector(ui: &mut egui::Ui, state: &mut FittingTabState) {
    ui.label(
        RichText::new("SHIP")
            .color(theme::BONE_IVORY)
            .small()
            .strong(),
    );
    let r_ship = ui.add(
        egui::TextEdit::singleline(&mut state.ship_search)
            .desired_width(f32::INFINITY)
            .hint_text(theme::placeholder("Search hull...")),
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
                        let Some(&(hull_name, _)) = state.all_ships.get(ship_idx) else {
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
                .color(theme::BONE_IVORY)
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
        .color(theme::BONE_IVORY)
        .small(),
    );
}

/// Render the hover tooltip for an entry in the left module browser.
fn render_module_hover_tooltip(ui: &mut egui::Ui, m: &CachedModuleMeta) {
    ui.label(RichText::new(format!("{} ({})", m.name, m.info.category)).strong());
    ui.label(format!(
        "Slot: {} · CPU {:.1} tf · PG {:.1} MW · Cap {:.1} GJ",
        m.info.slot, m.info.cpu, m.info.powergrid, m.info.cap_need
    ));
    let desc = module_description(m.name);
    if !desc.is_empty() {
        ui.separator();
        ui.label(RichText::new(desc).small());
    }
}

/// Render the searchable, slot-filtered module browser list and fit button.
fn show_module_browser(ui: &mut egui::Ui, state: &mut FittingTabState) {
    ui.add_space(6.0);
    ui.label(
        RichText::new("MARKET / MODULES")
            .color(theme::BONE_IVORY)
            .small()
            .strong(),
    );
    ui.add(
        egui::TextEdit::singleline(&mut state.module_search)
            .desired_width(f32::INFINITY)
            .hint_text(theme::placeholder("Search 4,065 modules...")),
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
    let list_h = (ui.available_height() - 44.0).max(38.0);
    let mut double_clicked_mod: Option<&'static str> = None;
    let row_h = 44.0;
    theme::well_frame().show(ui, |ui| {
        ui.set_min_size(egui::vec2(ui.available_width(), list_h));
        ScrollArea::vertical()
            .id_salt("fit_mod_list")
            .min_scrolled_height(32.)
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
                    let cost = format!(
                        "{} · CPU {:.0} · PG {:.0} · Cap {:.0}",
                        m.info.slot, m.info.cpu, m.info.powergrid, m.info.cap_need
                    );
                    // Lay out each line separately so ellipsizing a long name never hides resource costs.
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), row_h),
                        egui::Sense::click(),
                    );
                    let painter = ui.painter_at(rect);
                    let fill = if sel {
                        theme::CARTEL_CRIMSON_DIM
                    } else if resp.hovered() {
                        theme::VOID_ELEVATED
                    } else {
                        theme::VOID_PANEL
                    };
                    painter.rect_filled(rect, 3., fill);
                    for (line, dy, pt, color) in [
                        (m.name, 4., 13.5, theme::BONE_WHITE),
                        (cost.as_str(), 23., 12., theme::BONE_IVORY),
                    ] {
                        let mut job = egui::text::LayoutJob::simple(
                            line.to_owned(),
                            egui::FontId::proportional(pt),
                            color,
                            (rect.width() - 12.).max(1.),
                        );
                        job.wrap.max_rows = 1;
                        job.wrap.break_anywhere = true;
                        let galley = ui.fonts(|fonts| fonts.layout_job(job));
                        painter.galley(rect.min + egui::vec2(6., dy), galley, color);
                    }
                    let resp = resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_ui(|ui| render_module_hover_tooltip(ui, m));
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
            egui::vec2(ui.available_width(), theme::CONTROL_HEIGHT),
            theme::slate_button("Fit to next empty slot"),
        )
        .clicked()
        && let Some(m) = state.selected_module.clone()
    {
        state.fit_module_by_name(&m);
    }
}

/// Render the left sidebar containing the ship selector and module browser.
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
                ScrollArea::vertical()
                    .id_salt("fit_browser_outer")
                    .show(ui, |ui| {
                        show_ship_selector(ui, state);
                        show_module_browser(ui, state);
                    });
            });
        });
}

/// Render CPU, Powergrid, and Calibration utilization progress bars.
fn show_fitting_resource_bars(ui: &mut egui::Ui, s: &FitStats) {
    ui.label(
        RichText::new("FITTING RESOURCES")
            .color(theme::BONE_IVORY)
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
            ui.label(RichText::new(lbl).size(12.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let txt = if unit.is_empty() {
                    format!("{:.0} / {:.0}", used, max)
                } else {
                    format!("{:.1} / {:.1}{}", used, max, unit)
                };
                ui.label(RichText::new(txt).size(12.0));
            });
        });
        ui.add(ProgressBar::new(frac).desired_height(5.0));
    }
}

/// Keep labels above values so the three groups stay aligned in a narrow fit.
fn breakdown_row<const N: usize>(ui: &mut egui::Ui, accent: Color32, cells: [(&str, String); N]) {
    ui.columns(N, |cols| {
        for (i, (col, (label, value))) in cols.iter_mut().zip(cells).enumerate() {
            let color = if i == 0 { accent } else { theme::BONE_IVORY };
            col.label(RichText::new(label).size(12.).strong().color(color));
            let size = (col.available_width() / (value.len() as f32 * 0.64))
                .clamp(11., if i == 0 { 16. } else { 14. });
            let fg = if i == 0 {
                accent
            } else if value == "0.0" {
                theme::BONE_MUTED
            } else {
                theme::BONE_WHITE
            };
            col.add(
                egui::Label::new(RichText::new(&value).monospace().size(size).color(fg)).truncate(),
            )
            .on_hover_text(value);
        }
    });
}

fn show_offense_and_tank_summary(ui: &mut egui::Ui, s: &FitStats) {
    ui.spacing_mut().item_spacing.y = 2.;
    breakdown_row(
        ui,
        theme::HUD_AMBER,
        [
            ("Volley", hp_text(s.alpha_volley)),
            ("Turret DPS", format!("{:.1}", s.turret_dps)),
            ("Missile DPS", format!("{:.1}", s.missile_dps)),
            ("Drone DPS", format!("{:.1}", s.drone_dps)),
        ],
    );
    ui.separator();
    breakdown_row(
        ui,
        theme::HUD_CYAN,
        [
            ("Tank EHP/s", format!("{:.1}", s.total_tank_ehps)),
            ("Active shield", format!("{:.1}", s.active_shield_ehps)),
            ("Active armor", format!("{:.1}", s.active_armor_ehps)),
            ("Passive shield", format!("{:.1}", s.passive_shield_ehps)),
        ],
    );
    ui.separator();
    breakdown_row(
        ui,
        theme::STATUS_ONLINE,
        [
            ("Active drones", format!("{} / 5", s.active_drones_count)),
            (
                "Bandwidth · Mbit/s",
                format!("{:.0} / {:.0}", s.drone_bw_used, s.drone_bw_max),
            ),
            (
                "Drone bay · m³",
                format!("{:.0} / {:.0}", s.drone_bay_used, s.drone_bay_max),
            ),
        ],
    );
}

/// Render capacitor stability pill and capacity/recharge/drain readouts.
fn show_capacitor_summary(ui: &mut egui::Ui, s: &FitStats) {
    ui.label(
        RichText::new("CAPACITOR SIMULATION")
            .color(theme::BONE_IVORY)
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
    let (cap_col, cap_bg) = if s.cap_stable {
        (theme::STATUS_ONLINE, theme::STATUS_ONLINE_BG)
    } else {
        (theme::CARTEL_ALERT, theme::CARTEL_CRIMSON_DIM)
    };
    theme::status_pill(ui, &cap_txt, cap_col, cap_bg, cap_col);
    ui.label(
        RichText::new(format!(
            "{:.0} GJ ({:.1}s) · Peak +{:.1} · Drain -{:.1} GJ/s",
            s.cap_capacity, s.cap_recharge_s, s.cap_peak_gj_s, s.cap_drain_gj_s
        ))
        .color(theme::BONE_IVORY)
        .small(),
    );
}

/// Render speed, align, warp, targeting metrics, and fitting legality warnings.
fn show_navigation_and_warnings(ui: &mut egui::Ui, state: &FittingTabState) {
    let s = &state.stats;
    ui.label(
        RichText::new("NAVIGATION & TARGETING")
            .color(theme::BONE_IVORY)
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
        .color(theme::BONE_IVORY)
        .small(),
    );

    if state.fit.hull.trim().is_empty() {
        return;
    }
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
                RichText::new(format!("Warning: {}", w))
                    .color(theme::CARTEL_ALERT)
                    .small(),
            );
        }
    }
}

/// Render the top telemetry sections of the right sidebar (fitting resources,
/// capacitor, and navigation).
fn show_right_telemetry_stats(ui: &mut egui::Ui, state: &FittingTabState) {
    let s = &state.stats;
    show_fitting_resource_bars(ui, s);
    ui.add_space(8.0);
    show_capacitor_summary(ui, s);
    ui.add_space(8.0);
    show_navigation_and_warnings(ui, state);
}

/// Render implant set, combat booster, and wormhole weather selectors.
fn show_implants_boosters_weather(ui: &mut egui::Ui, state: &mut FittingTabState) {
    ui.add_space(8.0);
    ui.label(
        RichText::new("IMPLANTS / BOOSTERS / WEATHER")
            .color(theme::BONE_IVORY)
            .small()
            .strong(),
    );
    show_implant_set_selector(ui, state);
    show_booster_selector(ui, state);
    show_weather_selectors(ui, state);
}

/// Render the implant-set selector and recalculate stats on change.
fn show_implant_set_selector(ui: &mut egui::Ui, state: &mut FittingTabState) {
    let implants = [
        "None",
        "High-grade Amulet",
        "High-grade Nirvana",
        "High-grade Crystal",
        "High-grade Asklepian",
        "High-grade Snake",
        "High-grade Nomad",
        "Mid-grade Amulet",
        "Mid-grade Nirvana",
        "Mid-grade Crystal",
        "Mid-grade Asklepian",
        "Mid-grade Snake",
        "Mid-grade Nomad",
        "Low-grade Amulet",
        "Low-grade Nirvana",
        "Low-grade Crystal",
        "Low-grade Asklepian",
        "Low-grade Snake",
        "Low-grade Nomad",
        "Genolution Core Augmentation",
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
}

/// Render the booster selector, selected booster rows, and removal controls.
fn show_booster_selector(ui: &mut egui::Ui, state: &mut FittingTabState) {
    let options = standard_booster_options();
    let mut picked_booster: Option<String> = None;
    let mut last_slot: Option<u8> = None;
    egui::ComboBox::from_id_salt("fit_booster_cb")
        .selected_text("Add Booster...")
        .width(ui.available_width())
        .height(420.0)
        .show_ui(ui, |ui| {
            for (slot, name) in options {
                if state
                    .fit
                    .boosters
                    .iter()
                    .any(|sel| sel.eq_ignore_ascii_case(name))
                {
                    continue;
                }
                if last_slot != Some(*slot) {
                    ui.label(
                        RichText::new(format!("Slot {}", slot))
                            .color(theme::BONE_IVORY)
                            .strong()
                            .small(),
                    );
                    ui.separator();
                    last_slot = Some(*slot);
                }
                if ui.selectable_label(false, name).clicked() {
                    picked_booster = Some(name.clone());
                }
            }
        });
    if let Some(name) = picked_booster {
        state.fit.boosters.push(name);
        state.stats = calculate_fit_stats(&state.fit);
    }
    if state.fit.boosters.is_empty() {
        ui.label(
            RichText::new("No boosters")
                .color(theme::BONE_IVORY)
                .small(),
        );
    } else {
        let mut remove_booster_idx: Option<usize> = None;
        for (idx, booster_name) in state.fit.boosters.iter().enumerate() {
            let label = match booster_slot(booster_name) {
                Some(slot) => format!("Slot {} · {}", slot, booster_name),
                None => booster_name.clone(),
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(label).small());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("✕").clicked() {
                        remove_booster_idx = Some(idx);
                    }
                });
            });
        }
        if let Some(idx) = remove_booster_idx
            && idx < state.fit.boosters.len()
        {
            state.fit.boosters.remove(idx);
            state.stats = calculate_fit_stats(&state.fit);
        }
    }
}

/// Render the wormhole weather-effect and weather-class selectors.
fn show_weather_selectors(ui: &mut egui::Ui, state: &mut FittingTabState) {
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
}

/// Render the EFT text editor, Import/Export/Open/Save buttons, and file status line.
fn show_eft_import_export(ui: &mut egui::Ui, state: &mut FittingTabState) {
    let height = (ui.available_height() - 74.).max(100.);
    theme::well_frame().show(ui, |ui| {
        ui.style_mut()
            .text_styles
            .insert(egui::TextStyle::Monospace, egui::FontId::monospace(15.));
        ScrollArea::vertical()
            .id_salt("fit_eft_text")
            .max_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut state.eft_input)
                        .code_editor()
                        .frame(false)
                        .text_color(theme::BONE_WHITE)
                        .desired_width(f32::INFINITY)
                        .min_size(egui::vec2(0., height))
                        .hint_text(theme::placeholder("Paste EFT text here…")),
                );
            });
    });
    ui.horizontal(|ui| {
        let bw = (ui.available_width() - 3. * ui.spacing().item_spacing.x) * 0.25;
        if ui
            .add_enabled(
                !state.eft_input.trim().is_empty(),
                theme::crimson_button("Import").min_size(egui::vec2(bw, theme::CONTROL_HEIGHT)),
            )
            .clicked()
        {
            let txt = state.eft_input.clone();
            state.load_eft(&txt);
        }
        if ui
            .add_sized(
                egui::vec2(bw, theme::CONTROL_HEIGHT),
                theme::slate_button("Export"),
            )
            .clicked()
        {
            let exp = export_eft(&state.fit);
            state.eft_input = exp.clone();
            ui.ctx().copy_text(exp);
        }
        if ui
            .add_enabled(
                !state.file_op_in_flight,
                theme::slate_button("Open .txt").min_size(egui::vec2(bw, theme::CONTROL_HEIGHT)),
            )
            .clicked()
        {
            spawn_open_eft_dialog(ui.ctx().clone(), state);
        }
        if ui
            .add_enabled(
                !state.file_op_in_flight,
                theme::slate_button("Save .txt").min_size(egui::vec2(bw, theme::CONTROL_HEIGHT)),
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
}

/// Render estimated ISK cost and A/B baseline comparison controls and delta readout.
fn show_cost_and_ab_compare(ui: &mut egui::Ui, state: &mut FittingTabState) {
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
}

/// Render the saved-fits library header, save button, and virtualized fit list.
fn show_saved_fits_library(ui: &mut egui::Ui, state: &mut FittingTabState) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("SAVED FITS LIBRARY")
                .color(theme::BONE_IVORY)
                .small()
                .strong(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Save Fit").clicked() && !state.fit.hull.is_empty() {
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

/// Render the lower half of the right sidebar: modifiers, A/B compare, and library.
fn show_modifiers_and_library(ui: &mut egui::Ui, state: &mut FittingTabState) {
    show_implants_boosters_weather(ui, state);

    show_cost_and_ab_compare(ui, state);
    show_saved_fits_library(ui, state);
}

/// Render the right sidebar panel wrapping telemetry stats (fitting resources,
/// capacitor, and navigation) and library controls.
fn show_right_panel(ui: &mut egui::Ui, state: &mut FittingTabState, right_w: f32) {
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
                        show_modifiers_and_library(ui, state);
                    });
            });
        });
}

/// Render all active slot racks (HIGH, MED, LOW, RIG, SUB) inside the center well.
fn show_slot_racks_well(ui: &mut egui::Ui, state: &mut FittingTabState) {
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
        let total_fitted = low_len + med_len + high_len + rig_len + fit.sub_slots.len();
        let mod_summaries = &stats.modules;

        let mut render_rack =
            |label, accent, max_slots, rack_offset, slots: &mut Vec<FittedModule>| {
                if max_slots > 0 || !slots.is_empty() {
                    let (c, e) = slot_rack_row(
                        ui,
                        SlotRackSpec {
                            label,
                            accent,
                            max_slots,
                            rack_offset,
                            total_fitted_mods: total_fitted,
                        },
                        slots,
                        mod_summaries,
                        cached_charges,
                    );
                    changed |= c;
                    fit_selected_now |= e;
                }
            };

        render_rack(
            "HIGH",
            theme::CARTEL_VERMILION,
            mh,
            low_len + med_len,
            &mut fit.high_slots,
        );
        render_rack("MED", theme::HUD_CYAN, mm, low_len, &mut fit.med_slots);
        render_rack("LOW", theme::HUD_AMBER, ml, 0, &mut fit.low_slots);
        render_rack(
            "RIG",
            theme::STATUS_ONLINE,
            mr,
            low_len + med_len + high_len,
            &mut fit.rig_slots,
        );
        render_rack(
            "SUB",
            Color32::from_rgb(176, 140, 212),
            ms,
            low_len + med_len + high_len + rig_len,
            &mut fit.sub_slots,
        );
    });
    if changed {
        state.sync_from_fit();
    }
    if fit_selected_now && let Some(sel_mod) = state.selected_module.clone() {
        state.fit_module_by_name(&sel_mod);
    }
}

/// Group whole hit points without losing precision to abbreviated units.
fn hp_text(value: f64) -> String {
    if !value.is_finite() {
        return "—".to_owned();
    }
    let digits = format!("{:.0}", value.max(0.));
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

// Stable colors identify damage types, independent of resistance strength.
const RAW_HP_COLOR: Color32 = Color32::from_rgb(0xCF, 0xAE, 0xFF);
const EHP_COLOR: Color32 = theme::STATUS_ONLINE;

fn show_defense_card(ui: &mut egui::Ui, s: &FitStats) {
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let metrics = [
            (
                "Omni EHP",
                hp_text(s.total_ehp),
                EHP_COLOR,
                "Effective HP against an equal mix of all four damage types",
            ),
            (
                "Lowest EHP",
                hp_text(s.lowest_ehp),
                theme::HUD_AMBER,
                "Lowest effective HP against a single damage type",
            ),
            (
                "DPS",
                format!("{:.1}", s.total_dps),
                theme::BONE_WHITE,
                "Total damage per second",
            ),
            (
                "Tank EHP/s",
                format!("{:.1}", s.total_tank_ehps),
                theme::HUD_CYAN,
                "Active and passive tank combined",
            ),
        ];
        ui.columns(4, |cols| {
            for (col, (title, value, color, tip)) in cols.iter_mut().zip(metrics) {
                col.label(RichText::new(title).color(theme::BONE_IVORY).size(12.))
                    .on_hover_text(tip);
                let size = (col.available_width() / (value.len() as f32 * 0.61)).clamp(12., 19.);
                col.add(
                    egui::Label::new(
                        RichText::new(&value)
                            .monospace()
                            .strong()
                            .size(size)
                            .color(color),
                    )
                    .truncate(),
                )
                .on_hover_text(value);
            }
        });
        ui.separator();
        let width = ui.available_width();
        let wide = width >= 515.;
        let hp_w = width * 0.188;
        let label_w = width * 0.16;
        let resist_w = (width - label_w - 2. * hp_w) / 4.;
        let widths = [label_w, hp_w, hp_w, resist_w, resist_w, resist_w, resist_w];
        let headings = if wide {
            [
                "Layer", "Raw HP", "EHP", "EM", "Thermal", "Kinetic", "Expl.",
            ]
        } else {
            ["Layer", "HP", "EHP", "EM", "THM", "KIN", "EXP"]
        };
        // Match the Combat HUD's EM, thermal, kinetic and explosive palette.
        let colors = [
            theme::BONE_IVORY,
            RAW_HP_COLOR,
            EHP_COLOR,
            theme::HUD_CYAN,
            theme::ARMOR_ORANGE,
            theme::HULL_GRAY,
            theme::CARTEL_ALERT,
        ];
        let mut line = |cells: [String; 7], header: bool, shade: bool| {
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(width, if header { 17. } else { 22. }),
                egui::Sense::hover(),
            );
            if shade {
                ui.painter().rect_filled(rect, 2., theme::INPUT_WELL);
            }
            let mut x = rect.left();
            for (i, (cell, w)) in cells.into_iter().zip(widths).enumerate() {
                let font = if header {
                    egui::FontId::proportional(12.)
                } else if i == 0 {
                    egui::FontId::proportional(13.)
                } else {
                    egui::FontId::monospace((w / (cell.len() as f32 * 0.66)).clamp(10., 13.))
                };
                let col = colors[i];
                let (at, align) = if i == 0 {
                    (x + 3., egui::Align2::LEFT_CENTER)
                } else {
                    (x + w - 3., egui::Align2::RIGHT_CENTER)
                };
                ui.painter()
                    .text(egui::pos2(at, rect.center().y), align, cell, font, col);
                x += w;
            }
        };
        line(headings.map(str::to_owned), true, false);
        for (name, hp, ehp, r) in [
            ("Shield", s.shield_hp, s.shield_ehp, &s.shield_resists),
            ("Armor", s.armor_hp, s.armor_ehp, &s.armor_resists),
            ("Hull", s.hull_hp, s.hull_ehp, &s.hull_resists),
        ] {
            let pct = |v: f64| format!("{:.0}%", v * 100.);
            line(
                [
                    name.to_owned(),
                    hp_text(hp),
                    hp_text(ehp),
                    pct(r.em),
                    pct(r.thermal),
                    pct(r.kinetic),
                    pct(r.explosive),
                ],
                false,
                name != "Armor",
            );
        }
    });
}

/// Render the central panel containing slot racks, defense profile,
/// offense & tank summary, and drone/cargo bays.
fn show_center_racks_and_defense(ui: &mut egui::Ui, state: &mut FittingTabState) {
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show_inside(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("fit_center_scroll")
                .show(ui, |ui| {
                    show_defense_card(ui, &state.stats);
                    show_slot_racks_well(ui, state);
                    theme::card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        show_offense_and_tank_summary(ui, &state.stats);
                    });
                    show_drone_and_cargo_bay(ui, state);
                });
        });
}

/// Parse an `"Item Name xQty"` input string into `(name, clamped_qty)`.
fn parse_stack_input(raw: &str, max_qty: usize) -> (String, usize) {
    let line = raw.trim();
    if let Some((n, q)) = line.rsplit_once(" x") {
        (
            n.trim().to_string(),
            q.trim().parse::<usize>().unwrap_or(1).clamp(1, max_qty),
        )
    } else {
        (line.to_string(), 1)
    }
}

/// Render the SDE-backed drone selector, quantity field, add button, and errors.
fn show_drone_selector(ui: &mut egui::Ui, state: &mut FittingTabState) {
    ui.label(
        RichText::new("DRONES")
            .color(theme::BONE_IVORY)
            .small()
            .strong(),
    );
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.drone_search)
                .desired_width((ui.available_width() - 80.0).max(100.0))
                .hint_text(theme::placeholder("Search drone...")),
        );
        ui.add(
            egui::DragValue::new(&mut state.drone_qty)
                .range(1..=10_000)
                .speed(1.0),
        )
        .on_hover_text("Quantity to add");
    });

    state.ensure_drone_list_cached();
    let mut picked_drone: Option<&'static str> = None;
    let selected_text = if state.drone_input.is_empty() {
        "Select drone...".to_string()
    } else {
        state.drone_input.clone()
    };
    egui::ComboBox::from_id_salt("fit_drone_selector_cb")
        .selected_text(selected_text)
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            if state.drone_list.is_empty() {
                ui.label(
                    RichText::new("No matching drones")
                        .color(theme::BONE_IVORY)
                        .small(),
                );
            }
            ScrollArea::vertical()
                .id_salt("fit_drone_cb_scroll")
                .max_height(260.0)
                .show_rows(ui, 20.0, state.drone_list.len(), |ui, range| {
                    for idx in range {
                        let Some(&drone_idx) = state.drone_list.get(idx) else {
                            continue;
                        };
                        let Some(&(drone_name, _)) = state.all_drones.get(drone_idx) else {
                            continue;
                        };
                        if ui
                            .selectable_label(state.drone_input == drone_name, drone_name)
                            .clicked()
                        {
                            picked_drone = Some(drone_name);
                        }
                    }
                });
        });
    if let Some(drone_name) = picked_drone {
        state.drone_input = drone_name.to_string();
        state.drone_error = None;
    }

    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                !state.drone_input.trim().is_empty(),
                theme::slate_button("+ Add Drone"),
            )
            .clicked()
        {
            match add_drone_stack(
                &mut state.fit,
                &state.drone_input,
                state.drone_qty.clamp(1, 10_000),
            ) {
                Ok(_) => {
                    state.drone_input.clear();
                    state.drone_search.clear();
                    state.drone_qty = 1;
                    state.drone_error = None;
                    state.sync_from_fit();
                }
                Err(e) => state.drone_error = Some(e),
            }
        }
        if !state.drone_input.trim().is_empty() {
            ui.label(
                RichText::new(format!("Selected: {}", state.drone_input))
                    .color(theme::BONE_IVORY)
                    .small(),
            );
        }
    });
    if let Some(error) = &state.drone_error {
        ui.label(RichText::new(error).color(theme::CARTEL_ALERT).small());
    }
}

/// Render the drone bay selector and virtualized drone stack list.
fn show_drone_bay_column(ui: &mut egui::Ui, state: &mut FittingTabState) {
    show_drone_selector(ui, state);
    let mut del_drone: Option<usize> = None;
    ScrollArea::vertical()
        .id_salt("fit_drones_scroll")
        .max_height(120.0)
        .show_rows(ui, 20.0, state.fit.drones.len(), |ui, range| {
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
}

/// Render the cargo bay input and virtualized cargo stack list.
fn show_cargo_bay_column(ui: &mut egui::Ui, state: &mut FittingTabState) {
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.cargo_input)
                .desired_width((ui.available_width() - 80.0).max(100.0))
                .hint_text(theme::placeholder("Add cargo (e.g. Hail M x2000)")),
        );
        if ui.add(theme::slate_button("+ Cargo")).clicked() && !state.cargo_input.trim().is_empty()
        {
            let (name, qty) = parse_stack_input(&state.cargo_input, 1_000_000);
            state.fit.cargo.push((name, qty));
            state.cargo_input.clear();
            state.sync_from_fit();
        }
    });
    let mut del_cargo: Option<usize> = None;
    ScrollArea::vertical()
        .id_salt("fit_cargo_scroll")
        .max_height(120.0)
        .show_rows(ui, 20.0, state.fit.cargo.len(), |ui, range| {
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
}

/// Render the two-column drone bay and cargo hold card.
fn show_drone_and_cargo_bay(ui: &mut egui::Ui, state: &mut FittingTabState) {
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if ui.available_width() < 510. {
            show_drone_bay_column(ui, state);
            ui.separator();
            show_cargo_bay_column(ui, state);
            return;
        }
        ui.columns(2, |cols| {
            show_drone_bay_column(&mut cols[0], state);
            show_cargo_bay_column(&mut cols[1], state);
        });
    });
}

/// Render the centered modal warning shown when a module exceeds hull slot or hardpoint limits.
fn show_limit_alert_modal(ctx: &egui::Context, state: &mut FittingTabState) {
    let Some(alert_msg) = state.fitting_alert.clone() else {
        return;
    };
    let mut open = true;
    let mut dismiss = false;
    egui::Window::new("Fitting Limit Reached")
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
                .color(theme::BONE_IVORY)
                .small(),
            );
            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_sized(
                        egui::vec2(84.0, theme::CONTROL_HEIGHT),
                        theme::crimson_button("OK"),
                    )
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

/// Render Tab 8 (Fitting Lab & CCP SDE Dogma Engine).
pub fn show(ui: &mut egui::Ui, state: &mut FittingTabState) {
    state.ensure_initialized();
    state.poll_file_op();
    show_header(ui, state);

    let avail_w = ui.available_width();
    if state.editing_eft {
        show_eft_import_export(ui, state);
    } else {
        let compact = avail_w < 1120.;
        if !compact || !state.compact_stats {
            show_left_browser(ui, state, (avail_w * 0.25).clamp(248., 310.));
        }
        if !compact || state.compact_stats {
            show_right_panel(ui, state, (avail_w * 0.25).clamp(286., 340.));
        }
        show_center_racks_and_defense(ui, state);
    }
    show_limit_alert_modal(ui.ctx(), state);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fitting_keeps_totals_and_editor_actions_in_view() {
        let ctx = egui::Context::default();
        theme::apply_angel_cartel_theme(&ctx);
        let mut state = FittingTabState {
            initialized: true,
            ..Default::default()
        };
        state.populate_master_indices();
        state.load_eft("[Caracal, Readability]\nDamage Control II\n\nLarge Shield Extender II");
        let totals = state.stats.total_ehp;
        assert!(totals > 0.);
        for (width, height) in [(760., 500.), (960., 640.), (1360., 840.)] {
            for (editor, stats) in [(false, false), (false, true), (true, false)] {
                state.compact_stats = stats;
                state.editing_eft = editor;
                if editor {
                    state.eft_input = "Large Shield Extender II\n".repeat(1000);
                }
                let bounds = egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width - 40., height - 156.),
                );
                let mut labels = Vec::new();
                for _ in 0..3 {
                    let out = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width, height),
                            )),
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default().frame(egui::Frame::NONE).show(
                                ctx,
                                |ui| {
                                    let mut tab =
                                        ui.new_child(egui::UiBuilder::new().max_rect(bounds));
                                    show(&mut tab, &mut state);
                                },
                            );
                        },
                    );
                    labels.clear();
                    for shape in out.shapes {
                        if let egui::Shape::Text(text) = shape.shape {
                            let box_rect = text.visual_bounding_rect();
                            if bounds.expand(2.).contains_rect(box_rect)
                                && shape.clip_rect.expand(2.).contains_rect(box_rect)
                            {
                                labels.push(text.galley.text().to_owned());
                            }
                        }
                    }
                }
                let expected = if editor {
                    ["Import", "Export", "Open .txt", "Save .txt"]
                } else {
                    ["Omni EHP", "Lowest EHP", "DPS", "Tank EHP/s"]
                };
                for key in expected {
                    assert!(
                        labels.iter().any(|s| s == key),
                        "Missing {key} at {width}: {labels:?}"
                    );
                }
                if !editor && (!stats || width >= 1160.) {
                    assert!(
                        labels.iter().any(|text| text.contains("· CPU")),
                        "Module costs not visible at {width}: {labels:?}"
                    );
                }
                assert_eq!(totals, state.stats.total_ehp);
            }
        }
    }
    #[test]
    fn only_nonblank_unknown_hulls_show_warnings() {
        let ctx = egui::Context::default();
        theme::apply_angel_cartel_theme(&ctx);
        let mut state = FittingTabState::default();
        for hull in ["", "  ", "Unknown test hull"] {
            state.fit.hull = hull.to_owned();
            state.stats = calculate_fit_stats(&state.fit);
            let output = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default()
                    .show(ctx, |ui| show_navigation_and_warnings(ui, &state));
            });
            let has_label = |label: &str| {
                output.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(t) if t.galley.text().contains(label)))
            };
            assert_eq!(
                has_label("Unknown EVE Online ship hull"),
                !hull.trim().is_empty()
            );
            assert!(!has_label("Fit legal"));
        }
    }
    #[test]
    fn readable_hp_values() {
        assert_eq!(hp_text(31659.), "31,659");
        assert_eq!(hp_text(1234567.8), "1,234,568");
        assert_eq!(hp_text(0.), "0");
        assert_eq!(hp_text(f64::NAN), "—");
    }

    #[test]
    fn drone_selector_index_uses_real_sde_drones_and_filters() {
        let mut state = FittingTabState::default();
        state.populate_master_indices();

        // The dropdown must be populated from real CAT_DRONE SDE types, not a hardcoded list.
        assert!(
            state.all_drones.len() > 100,
            "expected the full SDE drone catalog, got {}",
            state.all_drones.len()
        );
        assert!(
            state
                .all_drones
                .iter()
                .any(|(name, _)| *name == "Hobgoblin II"),
            "Hobgoblin II must be present in the SDE drone dropdown"
        );
        assert!(
            state
                .all_drones
                .iter()
                .all(|(name, _)| dogma_sde().resolve_type(name, Some(CAT_DRONE)).is_some()),
            "every dropdown entry must resolve to a real CAT_DRONE SDE type"
        );

        // Search filtering must narrow to canonical real drone names.
        state.drone_search = "hobgoblin".to_string();
        state.ensure_drone_list_cached();
        assert!(!state.drone_list.is_empty());
        assert!(state.drone_list.iter().all(|&i| {
            state.all_drones[i]
                .0
                .to_ascii_lowercase()
                .contains("hobgoblin")
        }));
        assert!(
            state
                .drone_list
                .iter()
                .any(|&i| state.all_drones[i].0 == "Hobgoblin II")
        );

        // Empty search restores the full list after the cache key changes.
        state.drone_search.clear();
        state.ensure_drone_list_cached();
        assert_eq!(state.drone_list.len(), state.all_drones.len());
    }
}
