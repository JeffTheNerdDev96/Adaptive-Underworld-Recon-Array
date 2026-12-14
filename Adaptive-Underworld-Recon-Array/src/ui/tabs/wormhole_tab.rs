// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 6: Anokis Wormhole Chain Mapper (Pan/Zoom 2D Graph + Mass/EOL Tracker)

//! Anokis Wormhole Chain Mapper tab: pan/zoom 2D topology graph, mass/EOL jump logger,
//! cosmic signature table, Probe Scanner paste parser, and async JSON chain persistence.

use crate::core::alerts::read_system_clipboard_text;
use crate::core::fast_hash::{FxHashMap, FxHashSet};
use crate::subsystems::wormhole::{
    CosmicSignature, LifetimeState, MassState, SIGNATURE_GROUPS, WH_CLASS_OPTIONS, WormholeChain,
    WormholeNode,
};
use crate::ui::theme;
use crossbeam_channel::{Receiver, bounded};
use egui::{
    Align, Color32, CornerRadius, FontId, Layout, Pos2, Rect, RichText, ScrollArea, Sense, Stroke,
    Vec2,
};
use std::fmt::Write as _;
use std::fs::File;
use std::io::Write as _;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

/// Result message returned from background wormhole chain file dialogs.
enum WhFileOpResult {
    Loaded {
        chain: WormholeChain,
        path_display: String,
    },
    Saved(String),
    Error(String),
    Cancelled,
}

/// Persistent UI state, layout caches, and async dialog handle for the Wormhole Chain tab.
pub struct WormholeTabState {
    pub chain: WormholeChain,
    pub selected_node_id: usize,
    pub auto_track_local: bool,
    pub home_sys_input: String,
    pub home_class_override: String,
    pub new_sys_name: String,
    pub new_wh_type: String,
    pub new_sys_class: String,
    pub new_mass_state: MassState,
    pub new_lifetime_preset: String,
    pub manual_sig_id: String,
    pub manual_sig_group: String,
    pub manual_sig_name: String,
    pub sig_filter: String,
    pub probe_paste: String,
    pub status_msg: String,
    pub canvas_pan: Vec2,
    pub canvas_zoom: f32,
    status_is_error: bool,
    chain_epoch: u64,
    last_timer_tick: Option<Instant>,
    last_timer_rev: u64,
    last_timer_epoch: u64,
    cached_eol_count: usize,
    cached_expired_count: usize,
    cached_layout_rev: u64,
    cached_layout_epoch: u64,
    cached_layout_zoom_bits: u32,
    depth_map: FxHashMap<usize, usize>,
    world_rects: FxHashMap<usize, Rect>,
    cached_kspace_exits: String,
    cached_conns: usize,
    cached_sig_rev: u64,
    cached_sig_epoch: u64,
    cached_sig_node_id: usize,
    cached_sig_filter: String,
    cached_sig_indices: Vec<usize>,
    file_op_rx: Option<Receiver<WhFileOpResult>>,
    file_op_in_flight: bool,
}

impl Default for WormholeTabState {
    fn default() -> Self {
        Self {
            chain: WormholeChain::default(),
            selected_node_id: 0,
            auto_track_local: false,
            home_sys_input: String::new(),
            home_class_override: "Auto".to_string(),
            new_sys_name: String::new(),
            new_wh_type: "K162".to_string(),
            new_sys_class: "Auto".to_string(),
            new_mass_state: MassState::Fresh,
            new_lifetime_preset: "Auto".to_string(),
            manual_sig_id: String::new(),
            manual_sig_group: "Wormhole".to_string(),
            manual_sig_name: String::new(),
            sig_filter: "All".to_string(),
            probe_paste: String::new(),
            status_msg: String::new(),
            canvas_pan: Vec2::ZERO,
            canvas_zoom: 1.0,
            status_is_error: false,
            chain_epoch: 0,
            last_timer_tick: None,
            last_timer_rev: u64::MAX,
            last_timer_epoch: u64::MAX,
            cached_eol_count: 0,
            cached_expired_count: 0,
            cached_layout_rev: u64::MAX,
            cached_layout_epoch: u64::MAX,
            cached_layout_zoom_bits: 0,
            depth_map: FxHashMap::default(),
            world_rects: FxHashMap::default(),
            cached_kspace_exits: String::new(),
            cached_conns: 0,
            cached_sig_rev: u64::MAX,
            cached_sig_epoch: u64::MAX,
            cached_sig_node_id: usize::MAX,
            cached_sig_filter: String::new(),
            cached_sig_indices: Vec::new(),
            file_op_rx: None,
            file_op_in_flight: false,
        }
    }
}

impl WormholeTabState {
    fn replace_chain(&mut self, chain: WormholeChain) {
        let home = chain
            .nodes
            .iter()
            .find(|node| node.parent_id.is_none())
            .or_else(|| chain.nodes.first());
        self.home_sys_input = home
            .map(|node| node.system_name.clone())
            .unwrap_or_default();
        self.home_class_override = "Auto".to_owned();
        self.selected_node_id = home.map_or(0, |node| node.id);
        self.chain = chain;
        self.chain_epoch = self.chain_epoch.wrapping_add(1);
        self.canvas_pan = Vec2::ZERO;
        self.canvas_zoom = 1.;
    }

    pub fn track_local(&mut self, loc: &str) {
        let first = self.chain.nodes.is_empty();
        self.selected_node_id = self.chain.track_pilot_jump(loc, self.selected_node_id);
        if first && let Some(home) = self.chain.nodes.first() {
            self.home_sys_input.clone_from(&home.system_name);
        }
    }

    /// Poll the background load/save file dialog channel and apply any completed result.
    fn poll_file_op(&mut self) {
        let Some(ref rx) = self.file_op_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(WhFileOpResult::Loaded {
                chain,
                path_display,
            }) => {
                self.replace_chain(chain);
                self.status_msg = format!("Loaded {}", path_display);
                self.status_is_error = false;
                self.file_op_rx = None;
                self.file_op_in_flight = false;
            }
            Ok(WhFileOpResult::Saved(path_display)) => {
                self.status_msg = format!("Saved {}", path_display);
                self.status_is_error = false;
                self.file_op_rx = None;
                self.file_op_in_flight = false;
            }
            Ok(WhFileOpResult::Error(err)) => {
                self.status_msg = err;
                self.status_is_error = true;
                self.file_op_rx = None;
                self.file_op_in_flight = false;
            }
            Ok(WhFileOpResult::Cancelled) | Err(crossbeam_channel::TryRecvError::Disconnected) => {
                self.file_op_rx = None;
                self.file_op_in_flight = false;
            }
            Err(crossbeam_channel::TryRecvError::Empty) => {}
        }
    }

    /// Refresh wormhole EOL/expired counts at most once per second or when chain state changes.
    fn update_timers_throttled(&mut self) -> (usize, usize) {
        let rev = self.chain.revision();
        let needs_tick = self
            .last_timer_tick
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
            || self.last_timer_rev != rev
            || self.last_timer_epoch != self.chain_epoch;
        if needs_tick {
            let (eol, exp) = self.chain.update_timers();
            self.cached_eol_count = eol;
            self.cached_expired_count = exp;
            self.last_timer_tick = Some(Instant::now());
            self.last_timer_rev = self.chain.revision();
            self.last_timer_epoch = self.chain_epoch;
        }
        (self.cached_eol_count, self.cached_expired_count)
    }

    /// Recompute cached node depths, world-space rectangles, connection count, and K-space exits.
    fn ensure_layout_cached(&mut self) {
        let rev = self.chain.revision();
        let zoom_bits = self.canvas_zoom.to_bits();
        if self.cached_layout_rev == rev
            && self.cached_layout_epoch == self.chain_epoch
            && self.cached_layout_zoom_bits == zoom_bits
        {
            return;
        }
        self.cached_layout_rev = rev;
        self.cached_layout_epoch = self.chain_epoch;
        self.cached_layout_zoom_bits = zoom_bits;

        self.compute_node_depths_and_rects();
        self.refresh_kspace_exits_cache();
    }

    /// Compute tree depth and zoomed world-space bounding rectangle for every chain node.
    fn compute_node_depths_and_rects(&mut self) {
        let n_nodes = self.chain.nodes.len();
        self.depth_map.clear();
        self.depth_map.reserve(n_nodes);
        self.world_rects.clear();
        self.world_rects.reserve(n_nodes);

        let mut parent_by_id: FxHashMap<usize, Option<usize>> =
            FxHashMap::with_capacity_and_hasher(n_nodes, Default::default());
        for n in &self.chain.nodes {
            parent_by_id.insert(n.id, n.parent_id);
        }

        let mut visited: FxHashSet<usize> =
            FxHashSet::with_capacity_and_hasher(16, Default::default());
        for n in &self.chain.nodes {
            let mut d = 0usize;
            let mut cur = n.parent_id;
            visited.clear();
            visited.insert(n.id);
            while let Some(pid) = cur {
                if !visited.insert(pid) || d >= 32 {
                    break;
                }
                d += 1;
                cur = parent_by_id.get(&pid).copied().flatten();
            }
            self.depth_map.insert(n.id, d);
        }

        let z = self.canvas_zoom;
        let node_w = 114.0 * z;
        let node_h = 42.0 * z;
        let mut row_counts: FxHashMap<usize, usize> = FxHashMap::default();
        for n in &self.chain.nodes {
            let d = self.depth_map.get(&n.id).copied().unwrap_or(0);
            let row = row_counts.get(&d).copied().unwrap_or(0);
            row_counts.insert(d, row + 1);
            let x = 16.0 * z + (d as f32) * (node_w + 42.0 * z);
            let y = 18.0 * z + (row as f32) * (node_h + 18.0 * z);
            self.world_rects.insert(
                n.id,
                Rect::from_min_size(Pos2::new(x, y), Vec2::new(node_w, node_h)),
            );
        }
    }

    /// Recompute cached total link count and formatted K-space exit summary string.
    fn refresh_kspace_exits_cache(&mut self) {
        let n_nodes = self.chain.nodes.len();
        self.cached_conns = n_nodes.saturating_sub(1) + self.chain.extra_links.len();
        self.cached_kspace_exits.clear();
        for n in &self.chain.nodes {
            if matches!(n.wh_class.as_str(), "Highsec" | "Lowsec" | "Nullsec") {
                if !self.cached_kspace_exits.is_empty() {
                    self.cached_kspace_exits.push_str(", ");
                }
                let _ = write!(
                    self.cached_kspace_exits,
                    "{} ({})",
                    n.system_name, n.wh_class
                );
            }
        }
        if self.cached_kspace_exits.is_empty() {
            self.cached_kspace_exits.push_str("None");
        }
    }

    /// Refresh the cached filtered signature index list for `node_id`.
    fn ensure_sig_filter_cached(&mut self, node_id: usize) {
        let rev = self.chain.revision();
        if self.cached_sig_rev == rev
            && self.cached_sig_epoch == self.chain_epoch
            && self.cached_sig_node_id == node_id
            && self.cached_sig_filter == self.sig_filter
        {
            return;
        }
        self.cached_sig_rev = rev;
        self.cached_sig_epoch = self.chain_epoch;
        self.cached_sig_node_id = node_id;
        self.cached_sig_filter.clone_from(&self.sig_filter);
        self.cached_sig_indices.clear();

        let Some(node) = self.chain.nodes.iter().find(|n| n.id == node_id) else {
            return;
        };
        let filter_all = self.sig_filter == "All";
        let filter_lower = self.sig_filter.trim().to_ascii_lowercase();
        for (idx, s) in node.signatures.iter().enumerate() {
            if filter_all || s.group.to_ascii_lowercase().contains(&filter_lower) {
                self.cached_sig_indices.push(idx);
            }
        }
    }
}

/// Map a wormhole or K-space class label to its HUD badge color.
fn wh_class_color(cls: &str) -> Color32 {
    match cls {
        "C1" => Color32::from_rgb(0x38, 0xBD, 0xF8),
        "C2" => Color32::from_rgb(0x22, 0xD3, 0xEE),
        "C3" => Color32::from_rgb(0x34, 0xD3, 0x99),
        "C4" => Color32::from_rgb(0xFA, 0xCC, 0x15),
        "C5" => Color32::from_rgb(0xFB, 0x92, 0x3C),
        "C6" => theme::CARTEL_ALERT,
        "Highsec" => Color32::from_rgb(0x52, 0xD6, 0x69),
        "Lowsec" => theme::HUD_AMBER,
        "Nullsec" => theme::CARTEL_CRIMSON,
        "Thera" => Color32::from_rgb(0xC0, 0x84, 0xFC),
        "Pochven" => Color32::from_rgb(0xF4, 0x3F, 0x5E),
        _ => theme::BONE_IVORY,
    }
}

/// Map a wormhole's mass and lifetime state to its graph edge stroke color.
fn mass_edge_color(m: MassState, l: LifetimeState) -> Color32 {
    if matches!(l, LifetimeState::EndOfLife | LifetimeState::Critical) {
        return Color32::from_rgb(0xC0, 0x84, 0xFC); // Purple EOL / Critical
    }
    match m {
        MassState::Fresh => theme::STATUS_ONLINE,
        MassState::Reduced => theme::HUD_AMBER,
        MassState::Critical | MassState::Verge => theme::CARTEL_ALERT,
    }
}

/// Convert a UI lifetime preset string into `(LifetimeState, Option<hours>)`.
fn preset_to_lifetime(preset: &str) -> (LifetimeState, Option<u32>) {
    match preset {
        "16h" => (LifetimeState::Stable, Some(16)),
        "24h" => (LifetimeState::Stable, Some(24)),
        "48h" => (LifetimeState::Stable, Some(48)),
        "4h EOL" => (LifetimeState::EndOfLife, Some(4)),
        "2h EOL" => (LifetimeState::Critical, Some(2)),
        "No Timer" => (LifetimeState::NoTimer, Some(0)),
        _ => (LifetimeState::Stable, None),
    }
}

/// Atomically write serialized chain JSON to `path` via a synced `.tmp` sibling file.
fn write_chain_atomic(path: &PathBuf, json: &str) -> Result<(), String> {
    let mut tmp_name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "anokis_chain.json".into());
    tmp_name.push(".tmp");
    let tmp_path = path.with_file_name(tmp_name);
    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp_path)?;
        f.write_all(json.as_bytes())?;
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

/// Spawn a background file-open dialog to load and sanitize a saved wormhole chain JSON file.
fn spawn_load_dialog(ctx: egui::Context, state: &mut WormholeTabState) {
    if state.file_op_in_flight {
        return;
    }
    let (tx, rx) = bounded(1);
    state.file_op_rx = Some(rx);
    state.file_op_in_flight = true;
    thread::spawn(move || {
        let res = match rfd::FileDialog::new()
            .add_filter("JSON", &["json"])
            .pick_file()
        {
            Some(path) => match std::fs::read_to_string(&path) {
                Ok(text) => match serde_json::from_str::<WormholeChain>(&text) {
                    Ok(mut loaded) => {
                        loaded.sanitize_after_load();
                        WhFileOpResult::Loaded {
                            chain: loaded,
                            path_display: path.display().to_string(),
                        }
                    }
                    Err(e) => WhFileOpResult::Error(format!(
                        "Invalid wormhole chain JSON in {}: {}",
                        path.display(),
                        e
                    )),
                },
                Err(e) => {
                    WhFileOpResult::Error(format!("Failed to read {}: {}", path.display(), e))
                }
            },
            None => WhFileOpResult::Cancelled,
        };
        let _ = tx.try_send(res);
        ctx.request_repaint();
    });
}

/// Spawn a background file-save dialog to serialize and atomically write the current chain.
fn spawn_save_dialog(ctx: egui::Context, state: &mut WormholeTabState) {
    if state.file_op_in_flight {
        return;
    }
    let chain_snapshot = state.chain.clone();
    let (tx, rx) = bounded(1);
    state.file_op_rx = Some(rx);
    state.file_op_in_flight = true;
    thread::spawn(move || {
        let res = match rfd::FileDialog::new()
            .add_filter("JSON", &["json"])
            .set_file_name("anokis_chain.json")
            .save_file()
        {
            Some(path) => match serde_json::to_string_pretty(&chain_snapshot) {
                Ok(json) => match write_chain_atomic(&path, &json) {
                    Ok(()) => WhFileOpResult::Saved(path.display().to_string()),
                    Err(e) => WhFileOpResult::Error(e),
                },
                Err(e) => WhFileOpResult::Error(format!("Serialization error: {}", e)),
            },
            None => WhFileOpResult::Cancelled,
        };
        let _ = tx.try_send(res);
        ctx.request_repaint();
    });
}

/// Render the left-hand home system controls and Auto-Track Local toggle in the top bar.
fn draw_home_controls(ui: &mut egui::Ui, state: &mut WormholeTabState) {
    theme::tab_kicker(ui, "ANOKIS");
    ui.add_space(6.0);
    ui.label(RichText::new("Home:").color(theme::BONE_IVORY).small());
    ui.add(
        egui::TextEdit::singleline(&mut state.home_sys_input)
            .desired_width(88.0)
            .hint_text(theme::placeholder("e.g. J105382")),
    );
    egui::ComboBox::from_id_salt("wh_home_cls")
        .selected_text(&state.home_class_override)
        .width(66.0)
        .show_ui(ui, |ui| {
            for &c in WH_CLASS_OPTIONS {
                ui.selectable_value(&mut state.home_class_override, c.to_string(), c);
            }
        });
    if ui
        .add_enabled(
            !state.home_sys_input.trim().is_empty(),
            theme::slate_button("Set Home"),
        )
        .clicked()
    {
        let id = state
            .chain
            .set_home_system(&state.home_sys_input, Some(&state.home_class_override));
        state.selected_node_id = id;
        state.status_msg = format!(
            "Home set to {} (existing chain preserved).",
            state.home_sys_input.trim()
        );
        state.status_is_error = false;
    }
    ui.checkbox(&mut state.auto_track_local, "Auto-Track Local")
        .on_hover_text("Automatically append/select systems as you jump in EVE Local chat");
}

/// Render the right-aligned chain management buttons (Reset, Load, Save, Clear Expired, Remove).
fn draw_chain_action_buttons(
    ui: &mut egui::Ui,
    state: &mut WormholeTabState,
    expired_count: usize,
) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if ui.add(theme::slate_button("Reset")).clicked() {
            state.replace_chain(WormholeChain::default());
            state.new_sys_name.clear();
            state.status_msg.clear();
            state.status_is_error = false;
        }
        if ui
            .add_enabled(!state.file_op_in_flight, theme::slate_button("Load"))
            .clicked()
        {
            spawn_load_dialog(ui.ctx().clone(), state);
        }
        if ui
            .add_enabled(
                !state.file_op_in_flight && !state.chain.nodes.is_empty(),
                theme::slate_button("Save"),
            )
            .clicked()
        {
            spawn_save_dialog(ui.ctx().clone(), state);
        }
        if expired_count > 0
            && ui
                .add(theme::slate_button(format!(
                    "Clear Expired ({})",
                    expired_count
                )))
                .clicked()
        {
            let removed = state.chain.clear_expired();
            state.status_msg = format!("Cleared {} expired wormhole branch(es).", removed);
            state.status_is_error = false;
            if !state
                .chain
                .nodes
                .iter()
                .any(|n| n.id == state.selected_node_id)
            {
                state.selected_node_id = state.chain.nodes.first().map(|n| n.id).unwrap_or(1);
            }
        }
        if ui
            .add_enabled(
                !state.chain.nodes.is_empty(),
                theme::slate_button("Remove Link"),
            )
            .clicked()
        {
            let id = state.selected_node_id;
            if state
                .chain
                .nodes
                .iter()
                .any(|n| n.id == id && n.parent_id.is_some())
            {
                state.chain.remove_system(id);
                state.selected_node_id = state.chain.nodes.first().map(|n| n.id).unwrap_or(1);
            }
        }
    });
}

/// Render the top Wormhole Chain toolbar with home selector and chain persistence actions.
fn draw_top_bar(ui: &mut egui::Ui, state: &mut WormholeTabState, expired_count: usize) {
    if ui.available_width() < 880. {
        ui.horizontal_wrapped(|ui| draw_home_controls(ui, state));
        ui.horizontal(|ui| draw_chain_action_buttons(ui, state, expired_count));
    } else {
        ui.horizontal(|ui| {
            draw_home_controls(ui, state);
            draw_chain_action_buttons(ui, state, expired_count);
        });
    }
}

/// Viewport and painting context shared across wormhole graph edge and node renderers.
struct WhCanvasCtx<'a> {
    painter: &'a egui::Painter,
    origin_offset: Vec2,
    cull_rect: Rect,
    zoom: f32,
}

/// Render the chain canvas header toolbar (Reset View and quick "+ Add Link" form).
fn draw_canvas_toolbar(ui: &mut egui::Ui, state: &mut WormholeTabState) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new("Chain Topology Graph")
                .color(theme::BONE_WHITE)
                .strong()
                .small(),
        );
        if ui.small_button("Reset View").clicked() {
            state.canvas_pan = Vec2::ZERO;
            state.canvas_zoom = 1.0;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(theme::crimson_button("+ Add Link")).clicked()
                && !state.new_sys_name.trim().is_empty()
            {
                let parent = Some(state.selected_node_id);
                let (l_state, l_hrs) = preset_to_lifetime(&state.new_lifetime_preset);
                let id = state.chain.add_system_with_options(
                    &state.new_sys_name,
                    parent,
                    &state.new_wh_type,
                    crate::subsystems::wormhole::WormholeSystemOptions {
                        class_override: Some(&state.new_sys_class),
                        mass_state: state.new_mass_state,
                        lifetime_state: l_state,
                        lifetime_hours_override: l_hrs,
                    },
                );
                state.selected_node_id = id;
                state.new_sys_name.clear();
            }
            egui::ComboBox::from_id_salt("wh_new_life")
                .selected_text(&state.new_lifetime_preset)
                .width(66.0)
                .show_ui(ui, |ui| {
                    for p in ["Auto", "24h", "16h", "48h", "4h EOL", "2h EOL", "No Timer"] {
                        ui.selectable_value(&mut state.new_lifetime_preset, p.to_string(), p);
                    }
                });
            egui::ComboBox::from_id_salt("wh_new_cls")
                .selected_text(&state.new_sys_class)
                .width(60.0)
                .show_ui(ui, |ui| {
                    for &c in WH_CLASS_OPTIONS {
                        ui.selectable_value(&mut state.new_sys_class, c.to_string(), c);
                    }
                });
            ui.add(
                egui::TextEdit::singleline(&mut state.new_wh_type)
                    .desired_width(48.0)
                    .hint_text(theme::placeholder("K162")),
            );
            ui.add(
                egui::TextEdit::singleline(&mut state.new_sys_name)
                    .desired_width(88.0)
                    .hint_text(theme::placeholder("System...")),
            );
        });
    });
}

/// Apply drag panning, scroll-wheel zooming, and finite-bounds clamping to the chain canvas.
fn handle_wh_canvas_pan_zoom(ui: &egui::Ui, state: &mut WormholeTabState, resp: &egui::Response) {
    if resp.dragged() {
        state.canvas_pan += resp.drag_delta();
    }
    if !state.canvas_pan.x.is_finite() || !state.canvas_pan.y.is_finite() {
        state.canvas_pan = Vec2::ZERO;
    } else {
        state.canvas_pan.x = state.canvas_pan.x.clamp(-20_000.0, 20_000.0);
        state.canvas_pan.y = state.canvas_pan.y.clamp(-20_000.0, 20_000.0);
    }

    if !state.canvas_zoom.is_finite() {
        state.canvas_zoom = 1.0;
    }
    if resp.hovered() {
        let scroll = ui.input(|i| i.raw_scroll_delta.y);
        if scroll.is_finite() && scroll.abs() > 0.1 {
            let factor = (scroll * 0.0015).clamp(-0.5, 0.5).exp();
            state.canvas_zoom = (state.canvas_zoom * factor).clamp(0.45, 2.2);
        }
    }
    state.canvas_zoom = state.canvas_zoom.clamp(0.45, 2.2);
}

/// Draw viewport-culled parent-child wormhole edges and cross-link loop edges.
fn draw_chain_edges(ctx: &WhCanvasCtx<'_>, state: &WormholeTabState) {
    let edge_font = FontId::proportional((11.0 * ctx.zoom).clamp(7.0, 16.0));
    for n in &state.chain.nodes {
        if let Some(pid) = n.parent_id
            && let (Some(&pr_w), Some(&cr_w)) =
                (state.world_rects.get(&pid), state.world_rects.get(&n.id))
        {
            let pr = pr_w.translate(ctx.origin_offset);
            let cr = cr_w.translate(ctx.origin_offset);
            let p0 = Pos2::new(pr.max.x, pr.center().y);
            let p1 = Pos2::new(cr.min.x, cr.center().y);
            if !Rect::from_two_pos(p0, p1).intersects(ctx.cull_rect) {
                continue;
            }
            let col = mass_edge_color(n.mass_state, n.lifetime_state);
            ctx.painter
                .line_segment([p0, p1], Stroke::new(2.0_f32, col));
            let mid = Pos2::new((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5 - 8.0 * ctx.zoom);
            ctx.painter.text(
                mid,
                egui::Align2::CENTER_CENTER,
                &n.incoming_wh_type,
                edge_font.clone(),
                col,
            );
        }
    }
    for link in &state.chain.extra_links {
        if let (Some(&r0_w), Some(&r1_w)) = (
            state.world_rects.get(&link.from_id),
            state.world_rects.get(&link.to_id),
        ) {
            let p0 = r0_w.translate(ctx.origin_offset).center();
            let p1 = r1_w.translate(ctx.origin_offset).center();
            if !Rect::from_two_pos(p0, p1).intersects(ctx.cull_rect) {
                continue;
            }
            let col = mass_edge_color(link.mass_state, link.lifetime_state);
            ctx.painter
                .line_segment([p0, p1], Stroke::new(1.5_f32, col));
        }
    }
}

/// Format the secondary status line displayed inside a chain node card.
fn format_node_subtitle(node: &WormholeNode) -> String {
    let rem = node.remaining_hours();
    if node.parent_id.is_none() {
        format!("{} • HOME", node.wh_class)
    } else if node.lifetime_state == LifetimeState::NoTimer {
        format!("{} • No Timer", node.wh_class)
    } else if rem <= 0.0 {
        format!("{} • EXPIRED", node.wh_class)
    } else {
        format!("{} • {:.1}h", node.wh_class, rem)
    }
}

/// Draw viewport-culled wormhole system node cards and update `selected_node_id` on click.
fn draw_chain_nodes(ctx: &WhCanvasCtx<'_>, state: &mut WormholeTabState, click_pos: Option<Pos2>) {
    let title_font = FontId::proportional((13.0 * ctx.zoom).clamp(8.0, 18.0));
    let sub_font = FontId::proportional((11.0 * ctx.zoom).clamp(7.0, 16.0));
    for n in &state.chain.nodes {
        let Some(&nr_w) = state.world_rects.get(&n.id) else {
            continue;
        };
        let nr = nr_w.translate(ctx.origin_offset);
        if let Some(cp) = click_pos
            && nr.contains(cp)
        {
            state.selected_node_id = n.id;
        }
        if !nr.intersects(ctx.cull_rect) {
            continue;
        }
        let is_sel = n.id == state.selected_node_id;
        let cls_col = wh_class_color(&n.wh_class);
        let fill = if is_sel {
            theme::BURNT_IRON_LIGHT
        } else {
            theme::VOID_PANEL
        };
        let stroke = if is_sel {
            Stroke::new(2.0_f32, theme::HUD_CYAN)
        } else {
            Stroke::new(1.2_f32, cls_col)
        };
        ctx.painter.rect_filled(nr, CornerRadius::same(6), fill);
        ctx.painter
            .rect_stroke(nr, CornerRadius::same(6), stroke, egui::StrokeKind::Inside);
        ctx.painter.text(
            Pos2::new(nr.min.x + 8.0 * ctx.zoom, nr.min.y + 12.0 * ctx.zoom),
            egui::Align2::LEFT_CENTER,
            &n.system_name,
            title_font.clone(),
            theme::BONE_WHITE,
        );
        ctx.painter.text(
            Pos2::new(nr.min.x + 8.0 * ctx.zoom, nr.min.y + 29.0 * ctx.zoom),
            egui::Align2::LEFT_CENTER,
            format_node_subtitle(n),
            sub_font.clone(),
            cls_col,
        );
    }
}

/// Render the bottom topology summary line and any transient file/parse status message.
fn draw_canvas_status_footer(ui: &mut egui::Ui, state: &WormholeTabState, eol_count: usize) {
    ui.label(
        RichText::new(format!(
            "Nodes: {} | Links: {} | EOL: {} | K-Space Exits: {}",
            state.chain.nodes.len(),
            state.cached_conns,
            eol_count,
            state.cached_kspace_exits
        ))
        .color(theme::BONE_MUTED)
        .small(),
    );
    if !state.status_msg.is_empty() {
        let col = if state.status_is_error {
            theme::CARTEL_ALERT
        } else {
            theme::HUD_CYAN
        };
        ui.label(RichText::new(&state.status_msg).color(col).small());
    }
}

/// Render the left-column interactive pan/zoom 2D wormhole chain topology canvas.
fn draw_chain_canvas(ui: &mut egui::Ui, state: &mut WormholeTabState, eol_count: usize) {
    theme::card_frame().show(ui, |ui| {
        ui.set_min_height(ui.available_height());
        draw_canvas_toolbar(ui, state);

        let canvas_h = (ui.available_height() - 48.0).max(240.0);
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), canvas_h),
            Sense::click_and_drag(),
        );
        handle_wh_canvas_pan_zoom(ui, state, &resp);

        state.ensure_layout_cached();
        let painter = ui.painter_at(rect);
        crate::ui::instruments::rift(ui, rect);
        painter.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT),
            egui::StrokeKind::Inside,
        );

        let canvas_ctx = WhCanvasCtx {
            painter: &painter,
            origin_offset: rect.min.to_vec2() + state.canvas_pan,
            cull_rect: rect.expand(40.0),
            zoom: state.canvas_zoom,
        };
        draw_chain_edges(&canvas_ctx, state);
        let click_pos = if resp.clicked() {
            resp.interact_pointer_pos()
        } else {
            None
        };
        draw_chain_nodes(&canvas_ctx, state, click_pos);
        draw_canvas_status_footer(ui, state, eol_count);
    });
}

/// Deferred mutations collected while rendering the selected wormhole node inspector.
#[derive(Default)]
struct SelectedNodeActions {
    log_jump_kg: Option<u64>,
    reset_mass: bool,
    remove_sig_id: Option<String>,
    manual_add: Option<(String, String, String)>,
    probe_to_ingest: Option<String>,
}

/// Computed pixel widths for each column in the cosmic signatures table.
struct SigTableCols {
    id: f32,
    group: f32,
    name: f32,
    pct: f32,
    updated: f32,
}

impl SigTableCols {
    /// Derive proportional column widths from the available well width.
    fn from_width(avail_w: f32) -> Self {
        let id = (avail_w * 0.16).max(58.0);
        let group = (avail_w * 0.19).max(66.0);
        let pct = (avail_w * 0.11).max(42.0);
        let updated = (avail_w * 0.15).max(54.0);
        let act = 26.0;
        let name = (avail_w - id - group - pct - updated - act - 24.0).max(70.0);
        Self {
            id,
            group,
            name,
            pct,
            updated,
        }
    }
}

/// Render the selected node title row (system name, class, weather pill, and statics).
fn draw_node_header(ui: &mut egui::Ui, node: &WormholeNode) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(&node.system_name)
                .color(theme::BONE_WHITE)
                .size(15.0)
                .strong(),
        );
        ui.label(
            RichText::new(&node.wh_class)
                .color(wh_class_color(&node.wh_class))
                .strong(),
        );
        if let Some(ref eff) = node.effect {
            theme::status_pill(
                ui,
                eff,
                theme::HUD_AMBER,
                theme::VOID_PANEL,
                theme::HUD_AMBER,
            );
        }
        if !node.statics.is_empty() {
            ui.label(
                RichText::new(format!("Statics: {}", node.statics.join(", ")))
                    .color(theme::HUD_CYAN)
                    .small(),
            );
        }
    });
}

/// Render incoming wormhole mass stats, quick roll jump buttons, and mass/lifetime selectors.
fn draw_node_mass_controls(
    ui: &mut egui::Ui,
    node: &mut WormholeNode,
    actions: &mut SelectedNodeActions,
) {
    if node.parent_id.is_none() {
        return;
    }
    let max_m = node.max_mass_kg.max(1);
    let pct_rem = (1.0 - (node.mass_used_kg as f64 / max_m as f64)).clamp(0.0, 1.0);
    let wh_dest = WormholeChain::lookup_wormhole_type(&node.incoming_wh_type)
        .map(|w| format!("Dest: {}", w.dest))
        .unwrap_or_default();
    ui.label(
        RichText::new(format!(
            "Link {} {} | Max Mass: {:.0}M kg | Max Jump: {:.0}M kg | Used: {:.0}M kg ({:.0}% left)",
            node.incoming_wh_type,
            wh_dest,
            node.max_mass_kg as f64 / 1_000_000.0,
            node.jump_mass_kg as f64 / 1_000_000.0,
            node.mass_used_kg as f64 / 1_000_000.0,
            pct_rem * 100.0
        ))
        .color(theme::BONE_IVORY)
        .small(),
    );
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Roll:").small());
        for (label, hint, mass_kg) in [
            ("+20M", "Cruiser / Destroyer", 20_000_000_u64),
            ("+100M", "Battleship Cold", 100_000_000_u64),
            ("+200M", "Battleship Hot (MWD/Higgs)", 200_000_000_u64),
            ("+300M", "Heavy Roller", 300_000_000_u64),
        ] {
            if ui.small_button(label).on_hover_text(hint).clicked() {
                actions.log_jump_kg = Some(mass_kg);
            }
        }
        if ui.small_button("Reset").clicked() {
            actions.reset_mass = true;
        }
        ui.separator();
        egui::ComboBox::from_id_salt("wh_mass_cb")
            .selected_text(node.mass_state.as_str())
            .width(106.0)
            .show_ui(ui, |ui| {
                for m in MassState::ALL {
                    ui.selectable_value(&mut node.mass_state, m, m.as_str());
                }
            });
        egui::ComboBox::from_id_salt("wh_life_cb")
            .selected_text(node.lifetime_state.as_str())
            .width(96.0)
            .show_ui(ui, |ui| {
                for l in LifetimeState::ALL {
                    ui.selectable_value(&mut node.lifetime_state, l, l.as_str());
                }
            });
    });
}

/// Render the wormhole system's anomaly weather modifier summary if an effect is present.
fn draw_node_weather_summary(ui: &mut egui::Ui, node: &WormholeNode) {
    if let Some(ref eff) = node.effect
        && let Some((desc, mods)) = WormholeChain::weather_effects(eff, &node.wh_class)
    {
        let mut summary = String::with_capacity(64);
        for (i, (k, v)) in mods.iter().take(4).enumerate() {
            if i > 0 {
                summary.push_str(", ");
            }
            let _ = write!(summary, "{}: {:+.0}%", k, v * 100.0);
        }
        ui.label(
            RichText::new(format!("{} ({})", desc, summary))
                .color(theme::BONE_MUTED)
                .small(),
        );
    }
}

/// Render a single cosmic signature row and return `true` if its delete button was clicked.
fn draw_signature_row(
    ui: &mut egui::Ui,
    sig: &CosmicSignature,
    cols: &SigTableCols,
    row_h: f32,
) -> bool {
    let mut removed = false;
    ui.horizontal(|ui| {
        ui.add_sized(
            [cols.id, row_h],
            egui::Label::new(
                RichText::new(&sig.sig_id)
                    .monospace()
                    .color(theme::HUD_CYAN)
                    .small(),
            )
            .truncate(),
        );
        ui.add_sized(
            [cols.group, row_h],
            egui::Label::new(RichText::new(&sig.group).small()).truncate(),
        );
        ui.add_sized(
            [cols.name, row_h],
            egui::Label::new(RichText::new(&sig.name).small()).truncate(),
        );
        ui.add_sized(
            [cols.pct, row_h],
            egui::Label::new(RichText::new(&sig.signal_pct).small()).truncate(),
        );
        ui.add_sized(
            [cols.updated, row_h],
            egui::Label::new(
                RichText::new(&sig.updated_at)
                    .color(theme::BONE_MUTED)
                    .small(),
            )
            .truncate(),
        );
        if ui.small_button("×").clicked() {
            removed = true;
        }
    });
    removed
}

/// Render the cosmic signatures header, group filter, and virtualized signature table.
fn draw_signatures_section(
    ui: &mut egui::Ui,
    node: &WormholeNode,
    sig_filter: &mut String,
    cached_sig_indices: &[usize],
    actions: &mut SelectedNodeActions,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("Cosmic Signatures ({})", node.signatures.len()))
                .color(theme::BONE_WHITE)
                .strong()
                .small(),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            egui::ComboBox::from_id_salt("wh_sig_filter")
                .selected_text(&*sig_filter)
                .width(88.0)
                .show_ui(ui, |ui| {
                    for f in ["All", "Wormhole", "Data", "Relic", "Gas", "Combat"] {
                        ui.selectable_value(sig_filter, f.to_string(), f);
                    }
                });
        });
    });

    let sig_h = (ui.available_height() - 125.0).max(110.0);
    theme::well_frame().show(ui, |ui| {
        let avail_w = ui.available_width();
        ui.set_min_size(Vec2::new(avail_w, sig_h));
        let cols = SigTableCols::from_width(avail_w);

        ui.horizontal(|ui| {
            ui.add_sized(
                [cols.id, 18.0],
                egui::Label::new(RichText::new("Sig ID").strong().small()),
            );
            ui.add_sized(
                [cols.group, 18.0],
                egui::Label::new(RichText::new("Group").strong().small()),
            );
            ui.add_sized(
                [cols.name, 18.0],
                egui::Label::new(RichText::new("Name").strong().small()),
            );
            ui.add_sized(
                [cols.pct, 18.0],
                egui::Label::new(RichText::new("Sig%").strong().small()),
            );
            ui.add_sized(
                [cols.updated, 18.0],
                egui::Label::new(RichText::new("Updated").strong().small()),
            );
        });
        ui.separator();

        let body_h = (sig_h - 28.0).max(80.0);
        let row_h = 20.0;
        ScrollArea::vertical()
            .id_salt("wh_sigs_scroll")
            .max_height(body_h)
            .show_rows(ui, row_h, cached_sig_indices.len(), |ui, range| {
                for idx in range {
                    let Some(&sig_idx) = cached_sig_indices.get(idx) else {
                        continue;
                    };
                    let Some(s) = node.signatures.get(sig_idx) else {
                        continue;
                    };
                    if draw_signature_row(ui, s, &cols, row_h) {
                        actions.remove_sig_id = Some(s.sig_id.clone());
                    }
                }
            });
    });
}

/// Render the manual single-signature add row (ID, group selector, site name, `+` button).
fn draw_manual_sig_input(
    ui: &mut egui::Ui,
    manual_sig_id: &mut String,
    manual_sig_group: &mut String,
    manual_sig_name: &mut String,
    actions: &mut SelectedNodeActions,
) {
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(manual_sig_id)
                .desired_width(64.0)
                .hint_text(theme::placeholder("ABC-123")),
        );
        egui::ComboBox::from_id_salt("wh_manual_sig_grp")
            .selected_text(&*manual_sig_group)
            .width(96.0)
            .show_ui(ui, |ui| {
                for &g in SIGNATURE_GROUPS {
                    ui.selectable_value(manual_sig_group, g.to_string(), g);
                }
            });
        ui.add(
            egui::TextEdit::singleline(manual_sig_name)
                .desired_width((ui.available_width() - 56.0).max(70.0))
                .hint_text(theme::placeholder("Site / WH code")),
        );
        if ui.add(theme::slate_button("+")).clicked() && !manual_sig_id.trim().is_empty() {
            actions.manual_add = Some((
                manual_sig_id.clone(),
                manual_sig_group.clone(),
                manual_sig_name.clone(),
            ));
            manual_sig_id.clear();
            manual_sig_name.clear();
        }
    });
}

/// Render the Probe Scanner multiline paste area and "Parse Scan" clipboard/paste button.
fn draw_probe_scan_input(
    ui: &mut egui::Ui,
    probe_paste: &mut String,
    actions: &mut SelectedNodeActions,
) {
    ui.horizontal(|ui| {
        theme::bounded_editor(
            ui,
            "wormhole_paste_0",
            2,
            (ui.available_width() - 95.).max(80.),
            egui::TextEdit::multiline(probe_paste).hint_text(theme::placeholder(
                "Paste EVE Probe Scanner rows (or click Parse Scan to read clipboard)...",
            )),
        );
        if ui.add(theme::crimson_button("Parse Scan")).clicked() {
            let text = if !probe_paste.trim().is_empty() {
                std::mem::take(probe_paste)
            } else {
                read_system_clipboard_text().unwrap_or_default()
            };
            if !text.trim().is_empty() {
                actions.probe_to_ingest = Some(text);
            }
        }
    });
}

/// Apply deferred mass, signature, and probe-scan mutations to the chain after rendering.
fn apply_selected_node_actions(
    state: &mut WormholeTabState,
    sel_id: usize,
    actions: SelectedNodeActions,
) {
    if let Some(kg) = actions.log_jump_kg {
        state.chain.log_mass_jump(sel_id, kg);
    }
    if actions.reset_mass {
        state.chain.reset_mass(sel_id);
    }
    if let Some(sid) = actions.remove_sig_id {
        state.chain.remove_signature(sel_id, &sid);
    }
    if let Some((sid, grp, nm)) = actions.manual_add {
        state
            .chain
            .add_or_update_signature(sel_id, &sid, &grp, &nm, "100%");
    }
    if let Some(text) = actions.probe_to_ingest {
        let added = state.chain.ingest_probe_scanner(sel_id, &text);
        state.status_msg = format!("Ingested {} cosmic signature(s).", added);
        state.status_is_error = false;
    }
}

/// Render the right-column inspector for the currently selected wormhole node and its signatures.
fn draw_selected_node_panel(ui: &mut egui::Ui, state: &mut WormholeTabState) {
    theme::card_frame().show(ui, |ui| {
        ui.set_min_height(ui.available_height());
        let sel_id = state.selected_node_id;
        state.ensure_sig_filter_cached(sel_id);

        let mut actions = SelectedNodeActions::default();
        let WormholeTabState {
            chain,
            sig_filter,
            manual_sig_id,
            manual_sig_group,
            manual_sig_name,
            probe_paste,
            cached_sig_indices,
            ..
        } = state;

        if let Some(node) = chain.nodes.iter_mut().find(|n| n.id == sel_id) {
            draw_node_header(ui, node);
            draw_node_mass_controls(ui, node, &mut actions);
            draw_node_weather_summary(ui, node);
            ui.add(
                egui::TextEdit::singleline(&mut node.notes)
                    .desired_width(f32::INFINITY)
                    .hint_text(theme::placeholder("System tactical notes...")),
            );
            ui.separator();
            draw_signatures_section(ui, node, sig_filter, cached_sig_indices, &mut actions);
            draw_manual_sig_input(
                ui,
                manual_sig_id,
                manual_sig_group,
                manual_sig_name,
                &mut actions,
            );
            draw_probe_scan_input(ui, probe_paste, &mut actions);
        }

        apply_selected_node_actions(state, sel_id, actions);
    });
}

/// Render the Anokis Wormhole Chain Mapper tab (top bar, chain graph canvas, and node inspector).
pub fn show(ui: &mut egui::Ui, state: &mut WormholeTabState) {
    state.poll_file_op();
    let (eol_count, expired_count) = state.update_timers_throttled();

    draw_top_bar(ui, state, expired_count);
    if state.chain.nodes.is_empty() {
        theme::well_frame().show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.label("Enter a system and choose Set Home, or load a saved chain.");
            ui.small(if state.auto_track_local {
                "Waiting for the first system from Local."
            } else {
                "Enable Auto-Track Local to start with your next detected system change."
            });
            if !state.status_msg.is_empty() {
                ui.colored_label(
                    if state.status_is_error {
                        theme::CARTEL_ALERT
                    } else {
                        theme::BONE_IVORY
                    },
                    &state.status_msg,
                );
            }
        });
        return;
    }

    ui.columns(2, |cols| {
        draw_chain_canvas(&mut cols[0], state, eol_count);
        draw_selected_node_panel(&mut cols[1], state);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blank_chain_tracks_real_home_and_restores_saved_home() {
        let mut tab = WormholeTabState::default();
        assert!(tab.chain.nodes.is_empty() && tab.home_sys_input.is_empty());
        tab.track_local("  ");
        assert!(tab.chain.nodes.is_empty());
        tab.track_local("J105382");
        assert_eq!(tab.home_sys_input, "J105382");
        assert_eq!(tab.chain.nodes[0].incoming_wh_type, "HOME");
        assert!(tab.chain.nodes[0].parent_id.is_none());
        tab.track_local("Jita");
        assert_eq!(tab.chain.nodes[1].parent_id, Some(tab.chain.nodes[0].id));
        let json = serde_json::to_string(&tab.chain).expect("wormhole chain should serialize");
        tab.replace_chain(WormholeChain::default());
        assert!(tab.home_sys_input.is_empty() && tab.chain.nodes.is_empty());
        let mut saved: WormholeChain =
            serde_json::from_str(&json).expect("wormhole chain should deserialize");
        saved.sanitize_after_load();
        tab.replace_chain(saved);
        assert_eq!(tab.home_sys_input, "J105382");
        assert_eq!(tab.chain.nodes.len(), 2);
        assert_eq!(tab.selected_node_id, tab.chain.nodes[0].id);
    }
}
