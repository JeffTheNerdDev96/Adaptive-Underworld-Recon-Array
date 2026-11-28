// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Rust Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 6: Anokis Wormhole Chain Mapper

use crate::subsystems::wormhole::{LifetimeState, MassState, WormholeChain};
use crate::ui::theme;
use egui::{Color32, RichText, ScrollArea};

pub struct WormholeTabState {
    pub chain: WormholeChain,
    pub selected_node_id: usize,
    pub new_sys_name: String,
    pub new_wh_type: String,
    pub probe_paste: String,
    pub status_msg: String,
}

impl Default for WormholeTabState {
    fn default() -> Self {
        Self {
            chain: WormholeChain::default(),
            selected_node_id: 1,
            new_sys_name: String::new(),
            new_wh_type: "K162".to_string(),
            probe_paste: String::new(),
            status_msg: String::new(),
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
        _ => theme::BONE_IVORY,
    }
}

pub fn show(ui: &mut egui::Ui, state: &mut WormholeTabState) {
    ui.horizontal(|ui| {
        theme::section_heading(ui, "ANOKIS — WORMHOLE CHAIN MAPPER");
        ui.separator();
        if ui.button("Save Chain JSON").clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("JSON", &["json"])
                .set_file_name("anokis_chain.json")
                .save_file()
            {
                if let Ok(json) = serde_json::to_string_pretty(&state.chain) {
                    if std::fs::write(&path, json).is_ok() {
                        state.status_msg = format!("Saved chain to {}", path.display());
                    }
                }
            }
        }
        if ui.button("Load Chain JSON").clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("JSON", &["json"])
                .pick_file()
            {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    if let Ok(loaded) = serde_json::from_str::<WormholeChain>(&text) {
                        state.selected_node_id = loaded.nodes.first().map(|n| n.id).unwrap_or(1);
                        state.chain = loaded;
                        state.status_msg = format!("Loaded chain from {}", path.display());
                    }
                }
            }
        }
        if ui.button("Reset Chain").clicked() {
            state.chain = WormholeChain::default();
            state.selected_node_id = 1;
        }
        if !state.status_msg.is_empty() {
            ui.label(RichText::new(&state.status_msg).color(theme::STATUS_ONLINE).small());
        }
    });

    ui.separator();

    ui.columns(2, |cols| {
        // Left: Chain Topology Tree & Add Child Form
        cols[0].label(RichText::new("CHAIN TOPOLOGY").color(theme::HUD_AMBER).strong());
        cols[0].horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.new_sys_name)
                    .desired_width(120.0)
                    .hint_text("e.g. J123456 / Jita"),
            );
            ui.add(
                egui::TextEdit::singleline(&mut state.new_wh_type)
                    .desired_width(70.0)
                    .hint_text("K162 / B274"),
            );
            if ui.button("+ Add Connected System").clicked() && !state.new_sys_name.trim().is_empty() {
                let parent = Some(state.selected_node_id);
                let id = state
                    .chain
                    .add_system(&state.new_sys_name, parent, &state.new_wh_type);
                state.selected_node_id = id;
                state.new_sys_name.clear();
            }
        });

        cols[0].add_space(6.0);
        let nodes_snapshot = state.chain.nodes.clone();
        ScrollArea::vertical()
            .id_salt("wh_tree_scroll")
            .max_height(cols[0].available_height() - 10.0)
            .show(&mut cols[0], |ui| {
                // Depth calculation for visual indentation
                for node in &nodes_snapshot {
                    let mut depth = 0usize;
                    let mut cur_parent = node.parent_id;
                    while let Some(pid) = cur_parent {
                        depth += 1;
                        if depth > 12 {
                            break;
                        }
                        cur_parent = nodes_snapshot
                            .iter()
                            .find(|n| n.id == pid)
                            .and_then(|n| n.parent_id);
                    }
                    let is_selected = node.id == state.selected_node_id;
                    let indent = depth as f32 * 18.0;
                    ui.horizontal(|ui| {
                        ui.add_space(indent);
                        let badge = format!("[{}]", node.wh_class);
                        let lbl = format!(
                            "{} {} ({}) — {} | {}",
                            if depth > 0 { "↳" } else { "●" },
                            node.system_name,
                            node.incoming_wh_type,
                            node.mass_state.as_str(),
                            node.lifetime_state.as_str()
                        );
                        ui.label(RichText::new(badge).color(wh_class_color(&node.wh_class)).strong());
                        if ui.selectable_label(is_selected, lbl).clicked() {
                            state.selected_node_id = node.id;
                        }
                    });
                }
            });

        // Right: Selected System Inspector & Cosmic Signatures
        let mut remove_selected = false;
        if let Some(node) = state
            .chain
            .nodes
            .iter_mut()
            .find(|n| n.id == state.selected_node_id)
        {
            cols[1].horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} [{}]", node.system_name, node.wh_class))
                        .size(16.0)
                        .color(wh_class_color(&node.wh_class))
                        .strong(),
                );
                if node.parent_id.is_some() && ui.button("Delete Branch").clicked() {
                    remove_selected = true;
                }
            });

            if !node.statics.is_empty() {
                cols[1].label(
                    RichText::new(format!("Statics: {}", node.statics.join(", ")))
                        .color(theme::HUD_CYAN),
                );
            }

            if let Some(ref eff) = node.effect {
                cols[1].label(RichText::new(format!("Weather Phenomenon: {}", eff)).color(theme::HUD_AMBER).strong());
                if let Some((desc, mods)) = WormholeChain::weather_effects(eff, &node.wh_class) {
                    cols[1].label(RichText::new(desc).color(theme::BONE_MUTED).small());
                    for (k, v) in mods {
                        cols[1].label(format!("  • {}: {:+.0}%", k, v * 100.0));
                    }
                }
            }

            cols[1].horizontal(|ui| {
                ui.label("Mass:");
                ui.radio_value(&mut node.mass_state, MassState::Fresh, "Fresh");
                ui.radio_value(&mut node.mass_state, MassState::Reduced, "Reduced");
                ui.radio_value(&mut node.mass_state, MassState::Critical, "Crit");
            });
            cols[1].horizontal(|ui| {
                ui.label("Lifetime:");
                ui.radio_value(&mut node.lifetime_state, LifetimeState::Stable, "Stable");
                ui.radio_value(&mut node.lifetime_state, LifetimeState::EndOfLife, "EOL");
            });
            cols[1].horizontal(|ui| {
                ui.label("Notes:");
                ui.add(egui::TextEdit::singleline(&mut node.notes).desired_width(260.0));
            });

            cols[1].separator();
            cols[1].label(RichText::new("COSMIC SIGNATURES (Probe Scanner Paste)").color(theme::HUD_AMBER).strong());
            cols[1].add(
                egui::TextEdit::multiline(&mut state.probe_paste)
                    .desired_width(f32::INFINITY)
                    .desired_rows(3)
                    .hint_text("Paste EVE Probe Scanner table here (ABC-123\tCosmic Signature\tWormhole...)"),
            );
            let node_id = node.id;
            let sigs_clone = node.signatures.clone();
            if cols[1].button("Ingest Signatures").clicked() && !state.probe_paste.trim().is_empty() {
                let pasted = state.probe_paste.clone();
                let added = state.chain.ingest_probe_scanner(node_id, &pasted);
                state.status_msg = format!("Ingested/updated {} signature(s).", added);
                state.probe_paste.clear();
            }

            ScrollArea::vertical()
                .id_salt("wh_sigs_scroll")
                .max_height(cols[1].available_height() - 10.0)
                .show(&mut cols[1], |ui| {
                    egui::Grid::new("wh_sig_grid").striped(true).show(ui, |ui| {
                        ui.label(RichText::new("ID").strong());
                        ui.label(RichText::new("Group").strong());
                        ui.label(RichText::new("Name").strong());
                        ui.label(RichText::new("Signal").strong());
                        ui.end_row();
                        for s in &sigs_clone {
                            ui.label(RichText::new(&s.sig_id).monospace().color(theme::HUD_AMBER));
                            ui.label(&s.group);
                            ui.label(&s.name);
                            ui.label(&s.signal_pct);
                            ui.end_row();
                        }
                    });
                });
        }

        if remove_selected {
            let id = state.selected_node_id;
            state.chain.remove_system(id);
            state.selected_node_id = state.chain.nodes.first().map(|n| n.id).unwrap_or(1);
        }
    });
}
