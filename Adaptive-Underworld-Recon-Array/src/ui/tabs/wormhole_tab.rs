// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 6: Anokis Wormhole Chain Mapper (v1.0-beta layout, zero AI buttons)

use crate::subsystems::wormhole::{CosmicSignature, LifetimeState, MassState, WormholeChain};
use crate::ui::theme;
use egui::{Color32, RichText, ScrollArea};

pub struct WormholeTabState {
    pub chain: WormholeChain,
    pub selected_node_id: usize,
    pub home_sys_input: String,
    pub new_sys_name: String,
    pub new_wh_type: String,
    pub manual_sig_id: String,
    pub manual_sig_group: String,
    pub manual_sig_name: String,
    pub probe_paste: String,
    pub status_msg: String,
}

impl Default for WormholeTabState {
    fn default() -> Self {
        Self {
            chain: WormholeChain::default(),
            selected_node_id: 1,
            home_sys_input: "J115405".to_string(),
            new_sys_name: String::new(),
            new_wh_type: "K162".to_string(),
            manual_sig_id: String::new(),
            manual_sig_group: "Unscanned".to_string(),
            manual_sig_name: String::new(),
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
    // Top bar matching v1.0-beta screenshot
    ui.horizontal_wrapped(|ui| {
        theme::tab_kicker(ui, "ANOKIS");
        ui.add_space(6.0);
        ui.label(RichText::new("Home System:").color(theme::BONE_IVORY).small());
        ui.add(egui::TextEdit::singleline(&mut state.home_sys_input).desired_width(105.0).hint_text("e.g. J105382"));
        if ui.add(theme::slate_button("Set Home")).clicked() && !state.home_sys_input.trim().is_empty() {
            state.chain = WormholeChain { nodes: Vec::new(), next_id: 1 };
            let id = state.chain.add_system(&state.home_sys_input, None, "HOME");
            state.selected_node_id = id;
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(theme::slate_button("Reset Chain")).clicked() {
                state.chain = WormholeChain::default();
                state.selected_node_id = 1;
            }
            if ui.add(theme::slate_button("Load JSON")).clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                    if let Ok(text) = std::fs::read_to_string(&path) {
                        if let Ok(loaded) = serde_json::from_str::<WormholeChain>(&text) {
                            state.selected_node_id = loaded.nodes.first().map(|n| n.id).unwrap_or(1);
                            state.chain = loaded;
                            state.status_msg = format!("Loaded {}", path.display());
                        }
                    }
                }
            }
            if ui.add(theme::slate_button("Save JSON")).clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .set_file_name("anokis_chain.json")
                    .save_file()
                {
                    if let Ok(json) = serde_json::to_string_pretty(&state.chain) {
                        if std::fs::write(&path, json).is_ok() {
                            state.status_msg = format!("Saved {}", path.display());
                        }
                    }
                }
            }
            if ui.add(theme::slate_button("Remove Link")).clicked() {
                let id = state.selected_node_id;
                if state.chain.nodes.iter().any(|n| n.id == id && n.parent_id.is_some()) {
                    state.chain.remove_system(id);
                    state.selected_node_id = state.chain.nodes.first().map(|n| n.id).unwrap_or(1);
                }
            }
        });
    });

    // Main 2-column split: Chain Topology (left) + Selected System Signatures (right)
    ui.columns(2, |cols| {
        // Left: Chain Topology card
        theme::card_frame().show(&mut cols[0], |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Chain Topology").color(theme::BONE_WHITE).strong().small());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(theme::crimson_button("+ Add Link")).clicked()
                        && !state.new_sys_name.trim().is_empty()
                    {
                        let parent = Some(state.selected_node_id);
                        let id = state
                            .chain
                            .add_system(&state.new_sys_name, parent, &state.new_wh_type);
                        state.selected_node_id = id;
                        state.new_sys_name.clear();
                    }
                    ui.add(egui::TextEdit::singleline(&mut state.new_wh_type).desired_width(58.0).hint_text("K162"));
                    ui.add(egui::TextEdit::singleline(&mut state.new_sys_name).desired_width(110.0).hint_text("System..."));
                });
            });

            let topo_h = (ui.available_height() - 26.0).max(200.0);
            let nodes_snapshot = state.chain.nodes.clone();
            theme::well_frame().show(ui, |ui| {
                ui.set_min_size(egui::vec2(ui.available_width(), topo_h));
                ScrollArea::vertical()
                    .id_salt("anokis_topo_grid")
                    .max_height(topo_h)
                    .show(ui, |ui| {
                        egui::Grid::new("anokis_nodes_table")
                            .striped(true)
                            .min_col_width(56.0)
                            .show(ui, |ui| {
                                ui.label(RichText::new("System").strong().small());
                                ui.label(RichText::new("Class").strong().small());
                                ui.label(RichText::new("Link").strong().small());
                                ui.label(RichText::new("Mass").strong().small());
                                ui.label(RichText::new("Life").strong().small());
                                ui.end_row();
                                for node in &nodes_snapshot {
                                    let is_sel = node.id == state.selected_node_id;
                                    let prefix = if node.parent_id.is_some() { "  ↳ " } else { "● " };
                                    if ui
                                        .selectable_label(is_sel, format!("{}{}", prefix, node.system_name))
                                        .clicked()
                                    {
                                        state.selected_node_id = node.id;
                                    }
                                    ui.label(RichText::new(&node.wh_class).color(wh_class_color(&node.wh_class)).strong().small());
                                    ui.label(RichText::new(&node.incoming_wh_type).small());
                                    ui.label(RichText::new(node.mass_state.as_str()).small());
                                    ui.label(RichText::new(node.lifetime_state.as_str()).small());
                                    ui.end_row();
                                }
                            });
                    });
            });

            let conns = state.chain.nodes.len().saturating_sub(1);
            ui.label(
                RichText::new(format!("Nodes: {} | Active Connections: {}", state.chain.nodes.len(), conns))
                    .color(theme::BONE_MUTED)
                    .small(),
            );
        });

        // Right: Selected System & Signatures (zero AI brief button)
        theme::card_frame().show(&mut cols[1], |ui| {
            let sel_info = state
                .chain
                .nodes
                .iter()
                .find(|n| n.id == state.selected_node_id)
                .map(|n| (n.id, n.system_name.clone(), n.wh_class.clone(), n.statics.clone(), n.effect.clone(), n.signatures.clone()));

            if let Some((node_id, sys_name, wh_cls, statics, effect, sigs)) = sel_info {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("System: {} [{}]", sys_name, wh_cls))
                            .color(wh_class_color(&wh_cls))
                            .strong(),
                    );
                    if !statics.is_empty() {
                        ui.label(RichText::new(format!("Statics: {}", statics.join(", "))).color(theme::HUD_CYAN).small());
                    }
                    if let Some(ref eff) = effect {
                        ui.label(RichText::new(format!("Weather: {}", eff)).color(theme::HUD_AMBER).small());
                    }
                });

                // Mass / Lifetime quick selectors on selected node
                if let Some(node) = state.chain.nodes.iter_mut().find(|n| n.id == node_id) {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Mass:").small());
                        ui.radio_value(&mut node.mass_state, MassState::Fresh, "Fresh");
                        ui.radio_value(&mut node.mass_state, MassState::Reduced, "Reduced");
                        ui.radio_value(&mut node.mass_state, MassState::Critical, "Crit");
                        ui.separator();
                        ui.label(RichText::new("Life:").small());
                        ui.radio_value(&mut node.lifetime_state, LifetimeState::Stable, "Stable");
                        ui.radio_value(&mut node.lifetime_state, LifetimeState::EndOfLife, "EOL");
                    });
                }

                // Signatures table well
                let sig_h = (ui.available_height() - 68.0).max(160.0);
                theme::well_frame().show(ui, |ui| {
                    ui.set_min_size(egui::vec2(ui.available_width(), sig_h));
                    ScrollArea::vertical().id_salt("anokis_sigs_well").max_height(sig_h).show(ui, |ui| {
                        egui::Grid::new("anokis_sigs_grid")
                            .striped(true)
                            .min_col_width(68.0)
                            .show(ui, |ui| {
                                ui.label(RichText::new("ID").strong().small());
                                ui.label(RichText::new("Group").strong().small());
                                ui.label(RichText::new("Name").strong().small());
                                ui.label(RichText::new("Signal %").strong().small());
                                ui.end_row();
                                for s in &sigs {
                                    ui.label(RichText::new(&s.sig_id).monospace().color(theme::HUD_AMBER).small());
                                    ui.label(RichText::new(&s.group).small());
                                    ui.label(RichText::new(&s.name).small());
                                    ui.label(RichText::new(&s.signal_pct).small());
                                    ui.end_row();
                                }
                            });
                    });
                });

                // Bottom row 1: Manual Add Sig
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut state.manual_sig_id).desired_width(66.0).hint_text("ABC-123"));
                    ui.add(egui::TextEdit::singleline(&mut state.manual_sig_group).desired_width(88.0).hint_text("Group"));
                    let name_w = (ui.available_width() - 78.0).max(80.0);
                    ui.add(egui::TextEdit::singleline(&mut state.manual_sig_name).desired_width(name_w).hint_text("Site Name (e.g. Forgotten Core Data)"));
                    if ui.add(theme::crimson_button("+ Add Sig")).clicked() && !state.manual_sig_id.trim().is_empty() {
                        if let Some(node) = state.chain.nodes.iter_mut().find(|n| n.id == node_id) {
                            node.signatures.push(CosmicSignature {
                                sig_id: state.manual_sig_id.trim().to_uppercase(),
                                group: state.manual_sig_group.trim().to_string(),
                                name: state.manual_sig_name.trim().to_string(),
                                signal_pct: "100%".to_string(),
                            });
                            state.manual_sig_id.clear();
                            state.manual_sig_name.clear();
                        }
                    }
                });

                // Bottom row 2: Probe Scanner Paste + Ingest Probe Paste
                ui.horizontal(|ui| {
                    let paste_w = (ui.available_width() - 126.0).max(120.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut state.probe_paste)
                            .desired_width(paste_w)
                            .hint_text("Paste Probe Scanner clipboard rows here..."),
                    );
                    if ui.add(theme::slate_button("Ingest Probe Paste")).clicked()
                        && !state.probe_paste.trim().is_empty()
                    {
                        let pasted = std::mem::take(&mut state.probe_paste);
                        let added = state.chain.ingest_probe_scanner(node_id, &pasted);
                        state.status_msg = format!("Ingested {} signature(s).", added);
                    }
                });
            } else {
                ui.label(RichText::new("System: None Selected").color(theme::BONE_MUTED));
            }
        });
    });
}
