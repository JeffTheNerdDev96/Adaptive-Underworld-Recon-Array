// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 5: Interactive Stargate Map (search bar, 2D force-directed canvas,
// system intel sidebar, route planner, and map legend)

use crate::core::config::AppConfig;
use crate::subsystems::intel::IntelService;
use crate::subsystems::map::{eve_map, LocalSubgraph, RouteMode, RouteResult};
use crate::ui::theme;
use egui::{Color32, FontId, Pos2, RichText, ScrollArea, Sense, Stroke, Vec2};

pub struct MapTabState {
    pub search_input: String,
    pub center_system: String,
    pub selected_system: String,
    pub max_hops: usize,
    pub subgraph: Option<LocalSubgraph>,
    pub dest_system: String,
    pub avoid_csv: String,
    pub avoid_active_hostiles: bool,
    pub bridge_from: String,
    pub bridge_to: String,
    pub route_mode: RouteMode,
    pub route_result: Option<RouteResult>,
    pub pan_offset: Vec2,
    pub zoom: f32,
}

impl Default for MapTabState {
    fn default() -> Self {
        let subgraph = eve_map().build_local_subgraph("Jita", 3);
        Self {
            search_input: String::new(),
            center_system: "Jita".to_string(),
            selected_system: "Jita".to_string(),
            max_hops: 3,
            subgraph,
            dest_system: String::new(),
            avoid_csv: String::new(),
            avoid_active_hostiles: true,
            bridge_from: String::new(),
            bridge_to: String::new(),
            route_mode: RouteMode::Shortest,
            route_result: None,
            pan_offset: Vec2::ZERO,
            zoom: 1.0,
        }
    }
}

impl MapTabState {
    pub fn focus_system(&mut self, name: &str) {
        self.center_system = name.to_string();
        self.selected_system = name.to_string();
        self.subgraph = eve_map().build_local_subgraph(name, self.max_hops);
        self.pan_offset = Vec2::ZERO;
    }
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut MapTabState,
    intel: &IntelService,
    config: &mut AppConfig,
) {
    // Top bar: Wide search input + Go + Fit view + Alert range
    ui.horizontal(|ui| {
        let search_w = (ui.available_width() - 250.0).max(200.0);
        let r = ui.add(
            egui::TextEdit::singleline(&mut state.search_input)
                .desired_width(search_w)
                .hint_text("Search system name..."),
        );
        if (ui.add(theme::slate_button("Go")).clicked()
            || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))))
            && !state.search_input.trim().is_empty()
        {
            let target = state.search_input.trim().to_string();
            state.focus_system(&target);
        }
        if ui.add(theme::slate_button("Fit view")).clicked() {
            state.pan_offset = Vec2::ZERO;
            state.zoom = 1.0;
        }
        ui.label(RichText::new("Hops:").color(theme::BONE_MUTED).small());
        if ui.add(egui::DragValue::new(&mut state.max_hops).range(1..=5)).changed() {
            config.map_max_hops = state.max_hops;
            let cur = state.center_system.clone();
            state.focus_system(&cur);
        }
        ui.label(
            RichText::new(format!("Alert range: {} jumps", intel.alert_max_hops))
                .color(theme::BONE_MUTED)
                .small(),
        );
    });

    // Live system autocomplete suggestions via EveMap::search_systems
    if state.search_input.trim().len() >= 2 {
        let matches = eve_map().search_systems(state.search_input.trim(), 7);
        if !matches.is_empty() && !matches.iter().any(|m| m.eq_ignore_ascii_case(state.search_input.trim())) {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Matches:").color(theme::BONE_MUTED).small());
                for sys in matches {
                    if ui.small_button(&sys).clicked() {
                        state.search_input = sys.clone();
                        state.focus_system(&sys);
                    }
                }
            });
        }
    }

    // Right sidebar: system intel, route planner, map legend
    egui::SidePanel::right("map_right_sidebar")
        .resizable(true)
        .default_width(270.0)
        .frame(egui::Frame::NONE.inner_margin(egui::Margin { left: 8, right: 0, top: 0, bottom: 0 }))
        .show_inside(ui, |ui| {
            // 1. SYSTEM INTEL card
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("SYSTEM INTEL").color(theme::BONE_MUTED).small().strong());
                ui.separator();
                if let Some((_, sys)) = eve_map().lookup_system(&state.selected_system) {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&sys.name).color(theme::BONE_WHITE).size(15.0).strong());
                        ui.label(
                            RichText::new(format!("{:.1}", sys.security))
                                .color(theme::security_color(sys.security))
                                .strong(),
                        );
                    });
                    ui.label(RichText::new(format!("Region: {}", sys.region)).color(theme::BONE_MUTED).small());
                    if let Some(rep) = intel.active_threats.get(&sys.name) {
                        ui.label(
                            RichText::new(format!(
                                "⚠ {} (~{} hostiles): {}",
                                rep.threat_level.as_str(),
                                rep.pilot_count,
                                rep.raw_message
                            ))
                            .color(theme::CARTEL_ALERT)
                            .small(),
                        );
                    } else {
                        ui.label(RichText::new("No active hostile intel.").color(theme::STATUS_ONLINE).small());
                    }
                } else {
                    ui.label(RichText::new("Select a system or wait for location.").color(theme::BONE_MUTED).small());
                }
            });

            // 2. Tactical route planner card
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("TACTICAL ROUTE PLANNER (BFS)").color(theme::BONE_WHITE).small().strong());
                ui.add(egui::TextEdit::singleline(&mut state.center_system).desired_width(f32::INFINITY).hint_text("Origin"));
                ui.add(egui::TextEdit::singleline(&mut state.dest_system).desired_width(f32::INFINITY).hint_text("Destination (e.g. Amarr)"));
                ui.add(egui::TextEdit::singleline(&mut state.avoid_csv).desired_width(f32::INFINITY).hint_text("Avoid (e.g. Tama, Rancer)"));
                ui.horizontal(|ui| {
                    ui.radio_value(&mut state.route_mode, RouteMode::Shortest, "Short");
                    ui.radio_value(&mut state.route_mode, RouteMode::PreferHighsec, "Safer");
                    ui.radio_value(&mut state.route_mode, RouteMode::AvoidLowNull, "HS");
                });
                ui.checkbox(&mut state.avoid_active_hostiles, "Avoid active intel hostiles");
                ui.horizontal(|ui| {
                    if ui
                        .add_sized(egui::vec2(ui.available_width() - 68.0, 26.0), theme::crimson_button("Plot Route"))
                        .clicked()
                    {
                        let mut avoided: Vec<String> = state
                            .avoid_csv
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        config.avoided_systems = avoided.clone();
                        if state.avoid_active_hostiles {
                            for hostile_sys in intel.active_threats.keys() {
                                if !avoided.iter().any(|s| s.eq_ignore_ascii_case(hostile_sys)) {
                                    avoided.push(hostile_sys.clone());
                                }
                            }
                        }
                        state.route_result = eve_map().find_route_with_bridges(
                            &state.center_system,
                            &state.dest_system,
                            &avoided,
                            &config.ansiblex_bridges,
                            state.route_mode,
                        );
                    }
                    if ui.add_sized(egui::vec2(60.0, 26.0), theme::slate_button("Clear")).clicked() {
                        state.route_result = None;
                        state.dest_system.clear();
                    }
                });

                let mut focus_hop: Option<String> = None;
                if let Some(ref route) = state.route_result {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "{} jumps (HS:{} LS:{} NS:{})",
                            route.total_jumps, route.highsec_count, route.lowsec_count, route.nullsec_count
                        ))
                        .color(theme::ROUTE_PURPLE)
                        .strong()
                        .small(),
                    );
                    ScrollArea::vertical().id_salt("map_route_hops").max_height(96.0).show(ui, |ui| {
                        for (i, hop) in route.hops.iter().enumerate() {
                            let sec = eve_map().lookup_system(hop).map(|(_, s)| s.security).unwrap_or(0.0);
                            let has_threat = intel.active_threats.contains_key(hop);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("{:>2}.", i)).small());
                                ui.label(RichText::new(format!("{:.1}", sec)).color(theme::security_color(sec)).small());
                                let lbl = if has_threat { format!("⚠ {}", hop) } else { hop.clone() };
                                if ui.selectable_label(state.selected_system == *hop, lbl).clicked() {
                                    focus_hop = Some(hop.clone());
                                }
                            });
                        }
                    });
                }
                if let Some(hop) = focus_hop {
                    state.focus_system(&hop);
                }
            });

            // 2b. Ansiblex Jump Bridges card
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("ANSIBLEX JUMP BRIDGES").color(theme::HUD_CYAN).small().strong());
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut state.bridge_from).desired_width(84.0).hint_text("From"));
                    ui.add(egui::TextEdit::singleline(&mut state.bridge_to).desired_width(84.0).hint_text("To"));
                    if ui.add(theme::slate_button("+")).clicked()
                        && !state.bridge_from.trim().is_empty()
                        && !state.bridge_to.trim().is_empty()
                    {
                        config.ansiblex_bridges.push((
                            state.bridge_from.trim().to_string(),
                            state.bridge_to.trim().to_string(),
                        ));
                        let _ = config.save();
                        state.bridge_from.clear();
                        state.bridge_to.clear();
                    }
                });
                let mut remove_idx: Option<usize> = None;
                for (idx, (a, b)) in config.ansiblex_bridges.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{} ↔ {}", a, b)).color(theme::HUD_CYAN).small());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("×").clicked() {
                                remove_idx = Some(idx);
                            }
                        });
                    });
                }
                if let Some(idx) = remove_idx {
                    config.ansiblex_bridges.remove(idx);
                    let _ = config.save();
                }
            });

            // 3. Map legend card
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Map Legend").color(theme::BONE_WHITE).small().strong());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("● Highsec").color(theme::HUD_CYAN).small());
                    ui.label(RichText::new("● Lowsec").color(theme::HUD_AMBER).small());
                    ui.label(RichText::new("● Nullsec").color(theme::CARTEL_ALERT).small());
                });
                ui.label(RichText::new("◎ Gold ring: current location").color(theme::HUD_AMBER).small());
                ui.label(RichText::new("— Purple path: stargate route").color(theme::ROUTE_PURPLE).small());
                ui.label(RichText::new("◉ Red ring: active intel alert").color(theme::CARTEL_ALERT).small());
            });
        });

    // Left: Blackened-Metal 2D Stargate Bubble Graph Canvas
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show_inside(ui, |ui| {
            let canvas_h = (ui.available_height() - 22.0).max(200.0);
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), canvas_h), Sense::click_and_drag());
            if response.dragged() {
                state.pan_offset += response.drag_delta();
            }
            if response.hovered() {
                let scroll = ui.input(|i| i.raw_scroll_delta.y);
                if scroll.abs() > 0.1 {
                    state.zoom = (state.zoom * (1.0 + scroll * 0.0015)).clamp(0.4, 3.0);
                }
            }

            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 4.0, theme::BLACKENED_METAL);
            painter.rect_stroke(rect, 4.0, Stroke::new(1.0_f32, theme::BURNT_IRON_BORDER), egui::StrokeKind::Inside);

            let center_screen = rect.center() + state.pan_offset;
            let node_count = state.subgraph.as_ref().map(|g| g.nodes.len()).unwrap_or(0);

            if let Some(ref graph) = state.subgraph {
                let route_set: std::collections::HashSet<&str> = state
                    .route_result
                    .as_ref()
                    .map(|r| r.hops.iter().map(|s| s.as_str()).collect())
                    .unwrap_or_default();

                // Edges
                for &(u, v) in &graph.edges {
                    let nu = &graph.nodes[u];
                    let nv = &graph.nodes[v];
                    let pu = center_screen + Vec2::new(nu.x, nu.y) * state.zoom;
                    let pv = center_screen + Vec2::new(nv.x, nv.y) * state.zoom;
                    let on_route = route_set.contains(nu.name.as_str()) && route_set.contains(nv.name.as_str());
                    let stroke = if on_route {
                        Stroke::new(2.2_f32, theme::ROUTE_PURPLE)
                    } else {
                        Stroke::new(0.8_f32, Color32::from_rgb(0x30, 0x38, 0x42))
                    };
                    painter.line_segment([pu, pv], stroke);
                }

                // Nodes
                let mut clicked_system: Option<String> = None;
                for node in &graph.nodes {
                    let pos: Pos2 = center_screen + Vec2::new(node.x, node.y) * state.zoom;
                    let is_center = node.system_id == graph.center_id;
                    let has_threat = intel.active_threats.contains_key(&node.name);
                    let radius = if is_center { 7.5 } else { 4.5 } * state.zoom.sqrt();

                    if has_threat {
                        painter.circle_stroke(pos, radius + 5.0, Stroke::new(2.0_f32, theme::CARTEL_ALERT));
                    }
                    if is_center {
                        painter.circle_stroke(pos, radius + 3.5, Stroke::new(2.0_f32, theme::HUD_AMBER));
                    }
                    painter.circle_filled(pos, radius, theme::security_color(node.security));
                    painter.text(
                        pos + Vec2::new(radius + 4.0, -5.0),
                        egui::Align2::LEFT_TOP,
                        &node.name,
                        FontId::proportional(10.0),
                        if has_threat { theme::CARTEL_ALERT } else { theme::BONE_IVORY },
                    );

                    if response.clicked() {
                        if let Some(pointer) = response.interact_pointer_pos() {
                            if pointer.distance(pos) <= radius + 8.0 {
                                clicked_system = Some(node.name.clone());
                            }
                        }
                    }
                }

                if let Some(sys) = clicked_system {
                    state.selected_system = sys;
                }
            }

            ui.label(
                RichText::new(format!("{} systems within {} jumps.", node_count, state.max_hops))
                    .color(theme::BONE_MUTED)
                    .small(),
            );
        });
}
