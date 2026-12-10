// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 6: Anokis Wormhole Chain Mapper (Pan/Zoom 2D Graph + Mass/EOL Tracker)

use crate::core::alerts::read_system_clipboard_text;
use crate::core::fast_hash::{FxHashMap, FxHashSet};
use crate::subsystems::wormhole::{
    LifetimeState, MassState, SIGNATURE_GROUPS, WH_CLASS_OPTIONS, WormholeChain,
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

const LAZY_HOME_CHAIN_JSON: &str = r#"{"nodes":[{"id":1,"system_name":"J115405","wh_class":"C3","effect":null,"statics":[],"parent_id":null,"incoming_wh_type":"HOME","mass_state":"Fresh","lifetime_state":"Stable","created_at_utc":0,"max_mass_kg":2000000000,"jump_mass_kg":300000000,"mass_used_kg":0,"lifetime_hours":24,"notes":"","signatures":[]}],"next_id":2,"extra_links":[]}"#;

enum WhFileOpResult {
    Loaded {
        chain: WormholeChain,
        path_display: String,
    },
    Saved(String),
    Error(String),
    Cancelled,
}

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
    initialized: bool,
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
        let chain = serde_json::from_str::<WormholeChain>(LAZY_HOME_CHAIN_JSON)
            .unwrap_or_else(|_| WormholeChain::default());
        Self {
            chain,
            selected_node_id: 1,
            auto_track_local: false,
            home_sys_input: "J115405".to_string(),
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
            initialized: false,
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
    fn ensure_initialized(&mut self) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        if let Some(home) = self.chain.nodes.first_mut()
            && home.id == 1
            && home.created_at_utc == 0
        {
            let (cls, eff, statics) = WormholeChain::lookup_system_metadata(&home.system_name);
            home.wh_class = cls;
            home.effect = eff;
            home.statics = statics;
            home.created_at_utc = chrono::Utc::now().timestamp();
            self.chain_epoch = self.chain_epoch.wrapping_add(1);
        }
    }

    fn poll_file_op(&mut self) {
        let Some(ref rx) = self.file_op_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(WhFileOpResult::Loaded {
                chain,
                path_display,
            }) => {
                self.selected_node_id = chain.nodes.first().map(|n| n.id).unwrap_or(1);
                self.chain = chain;
                self.chain_epoch = self.chain_epoch.wrapping_add(1);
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

fn draw_top_bar(ui: &mut egui::Ui, state: &mut WormholeTabState, expired_count: usize) {
    ui.horizontal_wrapped(|ui| {
        theme::tab_kicker(ui, "ANOKIS");
        ui.add_space(6.0);
        ui.label(RichText::new("Home:").color(theme::BONE_IVORY).small());
        ui.add(
            egui::TextEdit::singleline(&mut state.home_sys_input)
                .desired_width(88.0)
                .hint_text("e.g. J105382"),
        );
        egui::ComboBox::from_id_salt("wh_home_cls")
            .selected_text(&state.home_class_override)
            .width(66.0)
            .show_ui(ui, |ui| {
                for &c in WH_CLASS_OPTIONS {
                    ui.selectable_value(&mut state.home_class_override, c.to_string(), c);
                }
            });
        if ui.add(theme::slate_button("Set Home")).clicked()
            && !state.home_sys_input.trim().is_empty()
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

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(theme::slate_button("Reset")).clicked() {
                state.chain = WormholeChain::default();
                state.chain_epoch = state.chain_epoch.wrapping_add(1);
                state.selected_node_id = 1;
                state.canvas_pan = Vec2::ZERO;
                state.canvas_zoom = 1.0;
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
                .add_enabled(!state.file_op_in_flight, theme::slate_button("Save"))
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
            if ui.add(theme::slate_button("Remove Link")).clicked() {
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
    });
}

fn draw_chain_canvas(ui: &mut egui::Ui, state: &mut WormholeTabState, eol_count: usize) {
    theme::card_frame().show(ui, |ui| {
        ui.set_min_height(ui.available_height());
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
                        .hint_text("K162"),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut state.new_sys_name)
                        .desired_width(88.0)
                        .hint_text("System..."),
                );
            });
        });

        let canvas_h = (ui.available_height() - 48.0).max(240.0);
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), canvas_h),
            Sense::click_and_drag(),
        );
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

        state.ensure_layout_cached();
        let origin_offset = rect.min.to_vec2() + state.canvas_pan;
        let cull_rect = rect.expand(40.0);
        let z = state.canvas_zoom;

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(6), theme::BLACKENED_METAL);
        painter.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT),
            egui::StrokeKind::Inside,
        );

        // Tree edges (culled to visible viewport)
        let edge_font = FontId::proportional((10.0 * z).clamp(7.0, 14.0));
        for n in &state.chain.nodes {
            if let Some(pid) = n.parent_id
                && let (Some(&pr_w), Some(&cr_w)) =
                    (state.world_rects.get(&pid), state.world_rects.get(&n.id))
            {
                let pr = pr_w.translate(origin_offset);
                let cr = cr_w.translate(origin_offset);
                let p0 = Pos2::new(pr.max.x, pr.center().y);
                let p1 = Pos2::new(cr.min.x, cr.center().y);
                if !Rect::from_two_pos(p0, p1).intersects(cull_rect) {
                    continue;
                }
                let col = mass_edge_color(n.mass_state, n.lifetime_state);
                painter.line_segment([p0, p1], Stroke::new(2.0_f32, col));
                let mid = Pos2::new((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5 - 8.0 * z);
                painter.text(
                    mid,
                    egui::Align2::CENTER_CENTER,
                    &n.incoming_wh_type,
                    edge_font.clone(),
                    col,
                );
            }
        }
        // Extra cross-links / loops (culled)
        for link in &state.chain.extra_links {
            if let (Some(&r0_w), Some(&r1_w)) = (
                state.world_rects.get(&link.from_id),
                state.world_rects.get(&link.to_id),
            ) {
                let p0 = r0_w.translate(origin_offset).center();
                let p1 = r1_w.translate(origin_offset).center();
                if !Rect::from_two_pos(p0, p1).intersects(cull_rect) {
                    continue;
                }
                let col = mass_edge_color(link.mass_state, link.lifetime_state);
                painter.line_segment([p0, p1], Stroke::new(1.5_f32, col));
            }
        }

        // Nodes (culled)
        let click_pos = if resp.clicked() {
            resp.interact_pointer_pos()
        } else {
            None
        };
        let title_font = FontId::proportional((12.0 * z).clamp(8.0, 16.0));
        let sub_font = FontId::proportional((10.0 * z).clamp(7.0, 14.0));
        for n in &state.chain.nodes {
            let Some(&nr_w) = state.world_rects.get(&n.id) else {
                continue;
            };
            let nr = nr_w.translate(origin_offset);
            if let Some(cp) = click_pos
                && nr.contains(cp)
            {
                state.selected_node_id = n.id;
            }
            if !nr.intersects(cull_rect) {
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
            painter.rect_filled(nr, CornerRadius::same(6), fill);
            painter.rect_stroke(nr, CornerRadius::same(6), stroke, egui::StrokeKind::Inside);
            painter.text(
                Pos2::new(nr.min.x + 8.0 * z, nr.min.y + 12.0 * z),
                egui::Align2::LEFT_CENTER,
                &n.system_name,
                title_font.clone(),
                theme::BONE_WHITE,
            );
            let rem = n.remaining_hours();
            let sub = if n.parent_id.is_none() {
                format!("{} • HOME", n.wh_class)
            } else if n.lifetime_state == LifetimeState::NoTimer {
                format!("{} • No Timer", n.wh_class)
            } else if rem <= 0.0 {
                format!("{} • EXPIRED", n.wh_class)
            } else {
                format!("{} • {:.1}h", n.wh_class, rem)
            };
            painter.text(
                Pos2::new(nr.min.x + 8.0 * z, nr.min.y + 29.0 * z),
                egui::Align2::LEFT_CENTER,
                sub,
                sub_font.clone(),
                cls_col,
            );
        }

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
    });
}

fn draw_selected_node_panel(ui: &mut egui::Ui, state: &mut WormholeTabState) {
    theme::card_frame().show(ui, |ui| {
        ui.set_min_height(ui.available_height());
        let sel_id = state.selected_node_id;
        state.ensure_sig_filter_cached(sel_id);

        let mut log_jump_kg: Option<u64> = None;
        let mut do_reset_mass = false;
        let mut remove_sig_id: Option<String> = None;
        let mut manual_add: Option<(String, String, String)> = None;
        let mut probe_to_ingest: Option<String> = None;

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

            if node.parent_id.is_some() {
                let max_m = node.max_mass_kg.max(1);
                let pct_rem =
                    (1.0 - (node.mass_used_kg as f64 / max_m as f64)).clamp(0.0, 1.0);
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
                    if ui
                        .small_button("+20M")
                        .on_hover_text("Cruiser / Destroyer")
                        .clicked()
                    {
                        log_jump_kg = Some(20_000_000);
                    }
                    if ui
                        .small_button("+100M")
                        .on_hover_text("Battleship Cold")
                        .clicked()
                    {
                        log_jump_kg = Some(100_000_000);
                    }
                    if ui
                        .small_button("+200M")
                        .on_hover_text("Battleship Hot (MWD/Higgs)")
                        .clicked()
                    {
                        log_jump_kg = Some(200_000_000);
                    }
                    if ui
                        .small_button("+300M")
                        .on_hover_text("Heavy Roller")
                        .clicked()
                    {
                        log_jump_kg = Some(300_000_000);
                    }
                    if ui.small_button("Reset").clicked() {
                        do_reset_mass = true;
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

            ui.add(
                egui::TextEdit::singleline(&mut node.notes)
                    .desired_width(f32::INFINITY)
                    .hint_text("System tactical notes..."),
            );
            ui.separator();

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
                let c_id = (avail_w * 0.16).max(58.0);
                let c_grp = (avail_w * 0.19).max(66.0);
                let c_pct = (avail_w * 0.11).max(42.0);
                let c_upd = (avail_w * 0.15).max(54.0);
                let c_act = 26.0;
                let c_name = (avail_w - c_id - c_grp - c_pct - c_upd - c_act - 24.0).max(70.0);

                ui.horizontal(|ui| {
                    ui.add_sized([c_id, 18.0], egui::Label::new(RichText::new("Sig ID").strong().small()));
                    ui.add_sized([c_grp, 18.0], egui::Label::new(RichText::new("Group").strong().small()));
                    ui.add_sized([c_name, 18.0], egui::Label::new(RichText::new("Name").strong().small()));
                    ui.add_sized([c_pct, 18.0], egui::Label::new(RichText::new("Sig%").strong().small()));
                    ui.add_sized([c_upd, 18.0], egui::Label::new(RichText::new("Updated").strong().small()));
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
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    [c_id, row_h],
                                    egui::Label::new(
                                        RichText::new(&s.sig_id)
                                            .monospace()
                                            .color(theme::HUD_CYAN)
                                            .small(),
                                    )
                                    .truncate(),
                                );
                                ui.add_sized(
                                    [c_grp, row_h],
                                    egui::Label::new(RichText::new(&s.group).small()).truncate(),
                                );
                                ui.add_sized(
                                    [c_name, row_h],
                                    egui::Label::new(RichText::new(&s.name).small()).truncate(),
                                );
                                ui.add_sized(
                                    [c_pct, row_h],
                                    egui::Label::new(RichText::new(&s.signal_pct).small()).truncate(),
                                );
                                ui.add_sized(
                                    [c_upd, row_h],
                                    egui::Label::new(
                                        RichText::new(&s.updated_at)
                                            .color(theme::BONE_MUTED)
                                            .small(),
                                    )
                                    .truncate(),
                                );
                                if ui.small_button("×").clicked() {
                                    remove_sig_id = Some(s.sig_id.clone());
                                }
                            });
                        }
                    });
            });

            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(manual_sig_id)
                        .desired_width(64.0)
                        .hint_text("ABC-123"),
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
                        .hint_text("Site / WH code"),
                );
                if ui.add(theme::slate_button("+")).clicked() && !manual_sig_id.trim().is_empty() {
                    manual_add = Some((
                        manual_sig_id.clone(),
                        manual_sig_group.clone(),
                        manual_sig_name.clone(),
                    ));
                    manual_sig_id.clear();
                    manual_sig_name.clear();
                }
            });

            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::multiline(probe_paste)
                        .desired_width((ui.available_width() - 95.0).max(140.0))
                        .desired_rows(2)
                        .hint_text(
                            "Paste EVE Probe Scanner rows (or click Parse Scan to read clipboard)...",
                        ),
                );
                if ui.add(theme::crimson_button("Parse Scan")).clicked() {
                    let text = if !probe_paste.trim().is_empty() {
                        std::mem::take(probe_paste)
                    } else {
                        read_system_clipboard_text().unwrap_or_default()
                    };
                    if !text.trim().is_empty() {
                        probe_to_ingest = Some(text);
                    }
                }
            });
        }

        if let Some(kg) = log_jump_kg {
            state.chain.log_mass_jump(sel_id, kg);
        }
        if do_reset_mass {
            state.chain.reset_mass(sel_id);
        }
        if let Some(sid) = remove_sig_id {
            state.chain.remove_signature(sel_id, &sid);
        }
        if let Some((sid, grp, nm)) = manual_add {
            state
                .chain
                .add_or_update_signature(sel_id, &sid, &grp, &nm, "100%");
        }
        if let Some(text) = probe_to_ingest {
            let added = state.chain.ingest_probe_scanner(sel_id, &text);
            state.status_msg = format!("Ingested {} cosmic signature(s).", added);
            state.status_is_error = false;
        }
    });
}

pub fn show(ui: &mut egui::Ui, state: &mut WormholeTabState) {
    state.ensure_initialized();
    state.poll_file_op();
    let (eol_count, expired_count) = state.update_timers_throttled();

    draw_top_bar(ui, state, expired_count);

    ui.columns(2, |cols| {
        draw_chain_canvas(&mut cols[0], state, eol_count);
        draw_selected_node_panel(&mut cols[1], state);
    });
}
