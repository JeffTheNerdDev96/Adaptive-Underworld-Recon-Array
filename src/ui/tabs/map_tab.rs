// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Rust Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 5: Interactive Stargate Map with Threat Overlays, BFS Route Planner & Avoidance

use crate::core::config::AppConfig;
use crate::subsystems::intel::IntelService;
use crate::subsystems::map::{eve_map, LocalSubgraph, RouteMode, RouteResult};
use crate::ui::theme;
use egui::{Color32, FontId, Pos2, RichText, ScrollArea, Sense, Stroke, Vec2};

pub struct MapTabState {
    pub center_system: String,
    pub max_hops: usize,
    pub subgraph: Option<LocalSubgraph>,
    pub dest_system: String,
    pub route_mode: RouteMode,
    pub route_result: Option<RouteResult>,
    pub avoid_input: String,
    pub pan_offset: Vec2,
    pub zoom: f32,
}

impl Default for MapTabState {
    fn default() -> Self {
        let subgraph = eve_map().build_local_subgraph("Jita", 3);
        Self {
            center_system: "Jita".to_string(),
            max_hops: 3,
            subgraph,
            dest_system: "Amarr".to_string(),
            route_mode: RouteMode::Shortest,
            route_result: None,
            avoid_input: String::new(),
            pan_offset: Vec2::ZERO,
            zoom: 1.0,
        }
    }
}

impl MapTabState {
    pub fn focus_system(&mut self, name: &str) {
        self.center_system = name.to_string();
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
    ui.horizontal(|ui| {
        theme::section_heading(ui, "NEW EDEN STARGATE MAP");
        ui.separator();
        ui.label("Center:");
        let r = ui.add(egui::TextEdit::singleline(&mut state.center_system).desired_width(120.0));
        if ui.button("Center").clicked()
            || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
        {
            let name = state.center_system.clone();
            state.focus_system(&name);
        }
        ui.label("Hops:");
        if ui.add(egui::DragValue::new(&mut state.max_hops).range(1..=5)).changed() {
            config.map_max_hops = state.max_hops;
            let name = state.center_system.clone();
            state.focus_system(&name);
        }
        if ui.button("Sync Pilot Loc").clicked() && !intel.pilot_system.is_empty() {
            state.focus_system(&intel.pilot_system);
        }
        if ui.button("Reset View").clicked() {
            state.pan_offset = Vec2::ZERO;
            state.zoom = 1.0;
        }
    });

    ui.separator();

    // Left sidebar: Route Planner & Avoidance; Right: Interactive Canvas
    egui::SidePanel::left("map_route_panel")
        .resizable(true)
        .default_width(260.0)
        .show_inside(ui, |ui| {
            ui.label(RichText::new("BFS ROUTE PLANNER").color(theme::HUD_AMBER).strong());
            ui.horizontal(|ui| {
                ui.label("Dest:");
                ui.add(egui::TextEdit::singleline(&mut state.dest_system).desired_width(140.0));
            });
            ui.horizontal(|ui| {
                ui.radio_value(&mut state.route_mode, RouteMode::Shortest, "Shortest");
                ui.radio_value(&mut state.route_mode, RouteMode::PreferHighsec, "Safer");
                ui.radio_value(&mut state.route_mode, RouteMode::AvoidLowNull, "Highsec");
            });
            if ui.button("Calculate Route").clicked() {
                state.route_result = eve_map().find_route(
                    &state.center_system,
                    &state.dest_system,
                    &config.avoided_systems,
                    state.route_mode,
                );
            }

            if let Some(ref route) = state.route_result {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "{} jumps (HS:{} LS:{} NS:{})",
                        route.total_jumps, route.highsec_count, route.lowsec_count, route.nullsec_count
                    ))
                    .color(theme::STATUS_ONLINE)
                    .strong(),
                );
                ScrollArea::vertical().id_salt("route_hops").max_height(180.0).show(ui, |ui| {
                    for (i, hop) in route.hops.iter().enumerate() {
                        let sec = eve_map()
                            .lookup_system(hop)
                            .map(|(_, s)| s.security)
                            .unwrap_or(0.0);
                        ui.horizontal(|ui| {
                            ui.label(format!("{:>2}.", i));
                            ui.label(RichText::new(format!("{:.1}", sec)).color(theme::security_color(sec)));
                            ui.label(hop);
                        });
                    }
                });
            }

            ui.separator();
            ui.label(RichText::new("SYSTEM AVOIDANCE").color(theme::HUD_AMBER).strong());
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut state.avoid_input).desired_width(130.0).hint_text("e.g. Tama"));
                if ui.button("Avoid").clicked() && !state.avoid_input.trim().is_empty() {
                    let s = state.avoid_input.trim().to_string();
                    if !config.avoided_systems.contains(&s) {
                        config.avoided_systems.push(s);
                    }
                    state.avoid_input.clear();
                }
            });
            let mut remove_idx = None;
            for (i, av) in config.avoided_systems.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(av).color(theme::CARTEL_ALERT));
                    if ui.small_button("✕").clicked() {
                        remove_idx = Some(i);
                    }
                });
            }
            if let Some(i) = remove_idx {
                config.avoided_systems.remove(i);
            }
        });

    egui::CentralPanel::default().show_inside(ui, |ui| {
        let avail = ui.available_size();
        let (rect, response) = ui.allocate_exact_size(avail, Sense::click_and_drag());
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

        let center_screen = rect.center() + state.pan_offset;
        let Some(ref graph) = state.subgraph else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "System not found in offline eve_map.json",
                FontId::proportional(15.0),
                theme::BONE_MUTED,
            );
            return;
        };

        let route_set: std::collections::HashSet<&str> = state
            .route_result
            .as_ref()
            .map(|r| r.hops.iter().map(|s| s.as_str()).collect())
            .unwrap_or_default();

        // Draw stargate edges
        for &(u, v) in &graph.edges {
            let nu = &graph.nodes[u];
            let nv = &graph.nodes[v];
            let pu = center_screen + Vec2::new(nu.x, nu.y) * state.zoom;
            let pv = center_screen + Vec2::new(nv.x, nv.y) * state.zoom;
            let on_route = route_set.contains(nu.name.as_str()) && route_set.contains(nv.name.as_str());
            let stroke = if on_route {
                Stroke::new(2.5_f32, theme::HUD_AMBER)
            } else {
                Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT)
            };
            painter.line_segment([pu, pv], stroke);
        }

        // Draw system nodes
        let mut clicked_system: Option<String> = None;
        for node in &graph.nodes {
            let pos: Pos2 = center_screen + Vec2::new(node.x, node.y) * state.zoom;
            let is_center = node.system_id == graph.center_id;
            let has_threat = intel.active_threats.contains_key(&node.name);
            let is_avoided = config
                .avoided_systems
                .iter()
                .any(|a| a.eq_ignore_ascii_case(&node.name));
            let radius = if is_center { 12.0 } else { 8.0 } * state.zoom.sqrt();

            if has_threat {
                painter.circle_stroke(pos, radius + 5.0, Stroke::new(2.5_f32, theme::CARTEL_ALERT));
            }
            let fill = if is_avoided {
                theme::CARTEL_CRIMSON_DIM
            } else {
                theme::security_color(node.security)
            };
            painter.circle_filled(pos, radius, fill);
            if is_center {
                painter.circle_stroke(pos, radius + 2.0, Stroke::new(2.0_f32, theme::BONE_WHITE));
            }

            painter.text(
                pos + Vec2::new(0.0, radius + 9.0),
                egui::Align2::CENTER_TOP,
                format!("{} ({:.1})", node.name, node.security),
                FontId::proportional(11.0),
                if has_threat { theme::CARTEL_ALERT } else { theme::BONE_WHITE },
            );

            if response.clicked() {
                if let Some(pointer) = response.interact_pointer_pos() {
                    if pointer.distance(pos) <= radius + 6.0 {
                        clicked_system = Some(node.name.clone());
                    }
                }
            }
        }

        if let Some(sys) = clicked_system {
            state.focus_system(&sys);
        }

        // Legend overlay
        painter.text(
            rect.left_top() + Vec2::new(10.0, 10.0),
            egui::Align2::LEFT_TOP,
            "Drag to pan • Scroll to zoom • Click node to re-center • Red ring = Active Intel Threat",
            FontId::proportional(11.0),
            Color32::from_rgb(0x9A, 0x92, 0x88),
        );
    });
}
