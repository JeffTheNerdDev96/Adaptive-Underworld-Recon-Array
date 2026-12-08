// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 6: Anokis Wormhole Chain Mapper (Pan/Zoom 2D Graph + Mass/EOL Tracker)

use crate::core::alerts::read_system_clipboard_text;
use crate::subsystems::wormhole::{
    LifetimeState, MassState, SIGNATURE_GROUPS, WH_CLASS_OPTIONS, WormholeChain,
};
use crate::ui::theme;
use egui::{Color32, CornerRadius, FontId, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Vec2};
use std::collections::HashMap;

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
}

impl Default for WormholeTabState {
    fn default() -> Self {
        Self {
            chain: WormholeChain::default(),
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

pub fn show(ui: &mut egui::Ui, state: &mut WormholeTabState) {
    let (eol_count, expired_count) = state.chain.update_timers();

    // Top bar: non-destructive Home, class override, auto-track, clear expired, remove, save/load/reset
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
        }
        ui.checkbox(&mut state.auto_track_local, "Auto-Track Local")
            .on_hover_text("Automatically append/select systems as you jump in EVE Local chat");

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(theme::slate_button("Reset")).clicked() {
                state.chain = WormholeChain::default();
                state.selected_node_id = 1;
                state.canvas_pan = Vec2::ZERO;
                state.canvas_zoom = 1.0;
            }
            if ui.add(theme::slate_button("Load")).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .pick_file()
                && let Ok(text) = std::fs::read_to_string(&path)
                && let Ok(loaded) = serde_json::from_str::<WormholeChain>(&text)
            {
                state.selected_node_id = loaded.nodes.first().map(|n| n.id).unwrap_or(1);
                state.chain = loaded;
                state.status_msg = format!("Loaded {}", path.display());
            }
            if ui.add(theme::slate_button("Save")).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .set_file_name("anokis_chain.json")
                    .save_file()
                && let Ok(json) = serde_json::to_string_pretty(&state.chain)
                && std::fs::write(&path, json).is_ok()
            {
                state.status_msg = format!("Saved {}", path.display());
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

    // Main 2-column split: Pan/Zoom 2D Chain Graph (left) + Details & Signatures (right)
    ui.columns(2, |cols| {
        // Left: Chain Topology Canvas
        theme::card_frame().show(&mut cols[0], |ui| {
            ui.set_min_height(ui.available_height());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Chain Topology Graph").color(theme::BONE_WHITE).strong().small());
                if ui.small_button("Reset View").clicked() {
                    state.canvas_pan = Vec2::ZERO;
                    state.canvas_zoom = 1.0;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
                    ui.add(egui::TextEdit::singleline(&mut state.new_wh_type).desired_width(48.0).hint_text("K162"));
                    ui.add(egui::TextEdit::singleline(&mut state.new_sys_name).desired_width(88.0).hint_text("System..."));
                });
            });

            // Interactive pan/zoom 2D graph canvas
            let canvas_h = (ui.available_height() - 48.0).max(240.0);
            let (rect, resp) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), canvas_h),
                Sense::click_and_drag(),
            );
            if resp.dragged() {
                state.canvas_pan += resp.drag_delta();
            }
            if resp.hovered() {
                let scroll = ui.input(|i| i.raw_scroll_delta.y);
                if scroll.abs() > 0.1 {
                    state.canvas_zoom = (state.canvas_zoom * (1.0 + scroll * 0.0015)).clamp(0.45, 2.2);
                }
            }

            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, CornerRadius::same(6), theme::BLACKENED_METAL);
            painter.rect_stroke(
                rect,
                CornerRadius::same(6),
                Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT),
                egui::StrokeKind::Inside,
            );

            let mut depth_map: HashMap<usize, usize> = HashMap::new();
            for n in &state.chain.nodes {
                let mut d = 0usize;
                let mut cur = n.parent_id;
                while let Some(pid) = cur {
                    d += 1;
                    if d > 16 {
                        break;
                    }
                    cur = state.chain.nodes.iter().find(|x| x.id == pid).and_then(|x| x.parent_id);
                }
                depth_map.insert(n.id, d);
            }

            let z = state.canvas_zoom;
            let mut row_counts: HashMap<usize, usize> = HashMap::new();
            let mut node_rects: HashMap<usize, Rect> = HashMap::new();
            let node_w = 114.0 * z;
            let node_h = 42.0 * z;
            for n in &state.chain.nodes {
                let d = *depth_map.get(&n.id).unwrap_or(&0);
                let row = *row_counts.get(&d).unwrap_or(&0);
                row_counts.insert(d, row + 1);
                let x = rect.min.x + state.canvas_pan.x + 16.0 * z + (d as f32) * (node_w + 42.0 * z);
                let y = rect.min.y + state.canvas_pan.y + 18.0 * z + (row as f32) * (node_h + 18.0 * z);
                node_rects.insert(n.id, Rect::from_min_size(Pos2::new(x, y), Vec2::new(node_w, node_h)));
            }

            // Tree edges
            for n in &state.chain.nodes {
                if let Some(pid) = n.parent_id
                    && let (Some(&pr), Some(&cr)) = (node_rects.get(&pid), node_rects.get(&n.id)) {
                        let p0 = Pos2::new(pr.max.x, pr.center().y);
                        let p1 = Pos2::new(cr.min.x, cr.center().y);
                        let col = mass_edge_color(n.mass_state, n.lifetime_state);
                        painter.line_segment([p0, p1], Stroke::new(2.0_f32, col));
                        let mid = Pos2::new((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5 - 8.0 * z);
                        painter.text(
                            mid,
                            egui::Align2::CENTER_CENTER,
                            &n.incoming_wh_type,
                            FontId::proportional((10.0 * z).clamp(7.0, 14.0)),
                            col,
                        );
                    }
            }
            // Extra cross-links / loops
            for link in &state.chain.extra_links {
                if let (Some(&r0), Some(&r1)) = (node_rects.get(&link.from_id), node_rects.get(&link.to_id)) {
                    let col = mass_edge_color(link.mass_state, link.lifetime_state);
                    painter.line_segment([r0.center(), r1.center()], Stroke::new(1.5_f32, col));
                }
            }

            // Nodes
            let click_pos = if resp.clicked() { resp.interact_pointer_pos() } else { None };
            for n in &state.chain.nodes {
                if let Some(&nr) = node_rects.get(&n.id) {
                    if let Some(cp) = click_pos
                        && nr.contains(cp) {
                            state.selected_node_id = n.id;
                        }
                    let is_sel = n.id == state.selected_node_id;
                    let cls_col = wh_class_color(&n.wh_class);
                    let fill = if is_sel { theme::BURNT_IRON_LIGHT } else { theme::VOID_PANEL };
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
                        FontId::proportional((12.0 * z).clamp(8.0, 16.0)),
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
                        FontId::proportional((10.0 * z).clamp(7.0, 14.0)),
                        cls_col,
                    );
                }
            }

            let conns = state.chain.nodes.len().saturating_sub(1) + state.chain.extra_links.len();
            let kspace_exits: Vec<String> = state
                .chain
                .nodes
                .iter()
                .filter(|n| matches!(n.wh_class.as_str(), "Highsec" | "Lowsec" | "Nullsec"))
                .map(|n| format!("{} ({})", n.system_name, n.wh_class))
                .collect();
            ui.label(
                RichText::new(format!(
                    "Nodes: {} | Links: {} | EOL: {} | K-Space Exits: {}",
                    state.chain.nodes.len(),
                    conns,
                    eol_count,
                    if kspace_exits.is_empty() { "None".to_string() } else { kspace_exits.join(", ") }
                ))
                .color(theme::BONE_MUTED)
                .small(),
            );
            if !state.status_msg.is_empty() {
                ui.label(RichText::new(&state.status_msg).color(theme::HUD_CYAN).small());
            }
        });

        // Right: Selected system details, rolling mass tracker & cosmic signatures
        theme::card_frame().show(&mut cols[1], |ui| {
            ui.set_min_height(ui.available_height());
            let sel_id = state.selected_node_id;
            let mut log_jump_kg: Option<u64> = None;
            let mut do_reset_mass = false;
            let mut remove_sig_id: Option<String> = None;
            let mut manual_add: Option<(String, String, String)> = None;
            let mut probe_to_ingest: Option<String> = None;

            if let Some(node) = state.chain.nodes.iter_mut().find(|n| n.id == sel_id) {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&node.system_name).color(theme::BONE_WHITE).size(15.0).strong());
                    ui.label(RichText::new(&node.wh_class).color(wh_class_color(&node.wh_class)).strong());
                    if let Some(ref eff) = node.effect {
                        theme::status_pill(ui, eff, theme::HUD_AMBER, theme::VOID_PANEL, theme::HUD_AMBER);
                    }
                    if !node.statics.is_empty() {
                        ui.label(RichText::new(format!("Statics: {}", node.statics.join(", "))).color(theme::HUD_CYAN).small());
                    }
                });

                if node.parent_id.is_some() {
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
                        if ui.small_button("+20M").on_hover_text("Cruiser / Destroyer").clicked() {
                            log_jump_kg = Some(20_000_000);
                        }
                        if ui.small_button("+100M").on_hover_text("Battleship Cold").clicked() {
                            log_jump_kg = Some(100_000_000);
                        }
                        if ui.small_button("+200M").on_hover_text("Battleship Hot (MWD/Higgs)").clicked() {
                            log_jump_kg = Some(200_000_000);
                        }
                        if ui.small_button("+300M").on_hover_text("Heavy Roller").clicked() {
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
                    && let Some((desc, mods)) = WormholeChain::weather_effects(eff, &node.wh_class) {
                        let summary: Vec<String> = mods.iter().take(4).map(|(k, v)| format!("{}: {:+.0}%", k, v * 100.0)).collect();
                        ui.label(RichText::new(format!("{} ({})", desc, summary.join(", "))).color(theme::BONE_MUTED).small());
                    }

                ui.add(egui::TextEdit::singleline(&mut node.notes).desired_width(f32::INFINITY).hint_text("System tactical notes..."));
                ui.separator();

                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Cosmic Signatures ({})", node.signatures.len())).color(theme::BONE_WHITE).strong().small());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        egui::ComboBox::from_id_salt("wh_sig_filter")
                            .selected_text(&state.sig_filter)
                            .width(88.0)
                            .show_ui(ui, |ui| {
                                for f in ["All", "Wormhole", "Data", "Relic", "Gas", "Combat"] {
                                    ui.selectable_value(&mut state.sig_filter, f.to_string(), f);
                                }
                            });
                    });
                });

                let sig_h = (ui.available_height() - 125.0).max(110.0);
                theme::well_frame().show(ui, |ui| {
                    ui.set_min_size(egui::vec2(ui.available_width(), sig_h));
                    ScrollArea::vertical().id_salt("wh_sigs_scroll").max_height(sig_h).show(ui, |ui| {
                        egui::Grid::new("wh_sigs_grid").striped(true).min_col_width(50.0).show(ui, |ui| {
                            ui.label(RichText::new("Sig ID").strong().small());
                            ui.label(RichText::new("Group").strong().small());
                            ui.label(RichText::new("Name").strong().small());
                            ui.label(RichText::new("Sig%").strong().small());
                            ui.label(RichText::new("Updated").strong().small());
                            ui.label(RichText::new("").small());
                            ui.end_row();
                            for s in &node.signatures {
                                if state.sig_filter != "All"
                                    && !s.group.to_ascii_lowercase().contains(&state.sig_filter.to_ascii_lowercase())
                                {
                                    continue;
                                }
                                ui.label(RichText::new(&s.sig_id).monospace().color(theme::HUD_CYAN).small());
                                ui.label(RichText::new(&s.group).small());
                                ui.label(RichText::new(&s.name).small());
                                ui.label(RichText::new(&s.signal_pct).small());
                                ui.label(RichText::new(&s.updated_at).color(theme::BONE_MUTED).small());
                                if ui.small_button("×").clicked() {
                                    remove_sig_id = Some(s.sig_id.clone());
                                }
                                ui.end_row();
                            }
                        });
                    });
                });

                // Manual add signature row (with SignatureGroup dropdown + upsert)
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut state.manual_sig_id).desired_width(64.0).hint_text("ABC-123"));
                    egui::ComboBox::from_id_salt("wh_manual_sig_grp")
                        .selected_text(&state.manual_sig_group)
                        .width(96.0)
                        .show_ui(ui, |ui| {
                            for &g in SIGNATURE_GROUPS {
                                ui.selectable_value(&mut state.manual_sig_group, g.to_string(), g);
                            }
                        });
                    ui.add(egui::TextEdit::singleline(&mut state.manual_sig_name).desired_width((ui.available_width() - 56.0).max(70.0)).hint_text("Site / WH code"));
                    if ui.add(theme::slate_button("+")).clicked() && !state.manual_sig_id.trim().is_empty() {
                        manual_add = Some((
                            state.manual_sig_id.clone(),
                            state.manual_sig_group.clone(),
                            state.manual_sig_name.clone(),
                        ));
                        state.manual_sig_id.clear();
                        state.manual_sig_name.clear();
                    }
                });

                // Probe Scanner bulk paste (falls back to system clipboard if box is empty)
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut state.probe_paste)
                            .desired_width((ui.available_width() - 95.0).max(140.0))
                            .desired_rows(2)
                            .hint_text("Paste EVE Probe Scanner rows (or click Parse Scan to read clipboard)..."),
                    );
                    if ui.add(theme::crimson_button("Parse Scan")).clicked() {
                        let text = if !state.probe_paste.trim().is_empty() {
                            std::mem::take(&mut state.probe_paste)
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
                state.chain.add_or_update_signature(sel_id, &sid, &grp, &nm, "100%");
            }
            if let Some(text) = probe_to_ingest {
                let added = state.chain.ingest_probe_scanner(sel_id, &text);
                state.status_msg = format!("Ingested {} cosmic signature(s).", added);
            }
        });
    });
}
