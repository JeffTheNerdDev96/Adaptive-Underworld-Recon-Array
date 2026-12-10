// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 5: Interactive Stargate Map (route-merged 250-node canvas, exact route
// edge highlighting, Origin/Dest/Waypoint rings, 5-tier severity star overlays
// with 120s downgrade protection, cursor-anchored zoom & true Fit View)

use crate::core::config::AppConfig;
use crate::subsystems::intel::{IntelService, ThreatLevel};
use crate::subsystems::map::{LocalSubgraph, RouteMode, RouteResult, eve_map};
use crate::ui::theme;
use egui::{Color32, FontId, Pos2, RichText, ScrollArea, Sense, Stroke, Vec2};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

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
    pub route_error: String,
    pub pan_offset: Vec2,
    pub zoom: f32,
    pub fit_view_requested: bool,
    /// 120-second threat downgrade protection cache `(ThreatLevel, Instant)`.
    threat_overlay_cache: HashMap<String, (ThreatLevel, Instant)>,
}

impl Default for MapTabState {
    fn default() -> Self {
        // Subgraph is built lazily on first Map tab open or explicit focus_system() call.
        Self {
            search_input: String::new(),
            center_system: "Jita".to_string(),
            selected_system: "Jita".to_string(),
            max_hops: 3,
            subgraph: None,
            dest_system: String::new(),
            avoid_csv: String::new(),
            avoid_active_hostiles: true,
            bridge_from: String::new(),
            bridge_to: String::new(),
            route_mode: RouteMode::Shortest,
            route_result: None,
            route_error: String::new(),
            pan_offset: Vec2::ZERO,
            zoom: 1.0,
            fit_view_requested: false,
            threat_overlay_cache: HashMap::new(),
        }
    }
}

impl MapTabState {
    /// Hydrate persistent map settings (origin, hop radius, avoided systems) from `AppConfig`.
    pub fn hydrate_from_config(&mut self, config: &AppConfig) {
        self.max_hops = config.map_max_hops;
        if !config.current_system.is_empty() {
            self.center_system = config.current_system.clone();
            self.selected_system = config.current_system.clone();
        }
        self.avoid_csv = config.avoided_systems.join(", ");
    }

    pub fn focus_system(&mut self, name: &str) {
        self.focus_system_with_bridges(name, &[]);
    }

    pub fn focus_system_with_bridges(&mut self, name: &str, bridges: &[(String, String)]) {
        self.center_system = name.to_string();
        self.selected_system = name.to_string();
        let hops: Vec<String> = self
            .route_result
            .as_ref()
            .map(|r| r.hops.clone())
            .unwrap_or_default();
        self.subgraph = eve_map().build_subgraph_with_route(name, self.max_hops, &hops, bridges);
        self.pan_offset = Vec2::ZERO;
    }

    fn rebuild_subgraph(&mut self, bridges: &[(String, String)]) {
        let hops: Vec<String> = self
            .route_result
            .as_ref()
            .map(|r| r.hops.clone())
            .unwrap_or_default();
        self.subgraph =
            eve_map().build_subgraph_with_route(&self.center_system, self.max_hops, &hops, bridges);
    }

    /// Resolve effective map threat level for `sys` with 120s downgrade protection.
    fn effective_threat(&mut self, sys: &str, intel: &IntelService) -> Option<ThreatLevel> {
        let now = Instant::now();
        let live = intel.active_threats.get(sys).map(|r| r.threat_level);
        if let Some(lvl) = live {
            let entry = self
                .threat_overlay_cache
                .entry(sys.to_string())
                .or_insert((lvl, now));
            if lvl >= entry.0 || now.duration_since(entry.1) >= Duration::from_secs(120) {
                *entry = (lvl, now);
            }
            return Some(entry.0);
        }
        if let Some(&(cached, ts)) = self.threat_overlay_cache.get(sys) {
            if now.duration_since(ts) < Duration::from_secs(120) && cached != ThreatLevel::Clear {
                return Some(cached);
            }
            self.threat_overlay_cache.remove(sys);
        }
        None
    }
}

fn threat_overlay_color(lvl: ThreatLevel) -> Color32 {
    match lvl {
        ThreatLevel::Critical => theme::CARTEL_ALERT,
        ThreatLevel::High => Color32::from_rgb(0xFB, 0x92, 0x3C),
        ThreatLevel::Elevated => Color32::from_rgb(0xFA, 0xCC, 0x15),
        ThreatLevel::Low => theme::HUD_CYAN,
        ThreatLevel::Clear => theme::STATUS_ONLINE,
    }
}

/// Draw a 4-point tactical star backdrop behind threatened systems.
fn draw_threat_star(painter: &egui::Painter, center: Pos2, outer_r: f32, col: Color32) {
    let inner_r = outer_r * 0.38;
    let mut pts = Vec::with_capacity(8);
    for i in 0..8 {
        let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
        let r = if i % 2 == 0 { outer_r } else { inner_r };
        pts.push(Pos2::new(
            center.x + angle.cos() * r,
            center.y + angle.sin() * r,
        ));
    }
    let fill = Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 55);
    painter.add(egui::Shape::convex_polygon(
        pts,
        fill,
        Stroke::new(1.2_f32, col),
    ));
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut MapTabState,
    intel: &IntelService,
    config: &mut AppConfig,
) {
    if state.subgraph.is_none() && !state.center_system.is_empty() {
        state.rebuild_subgraph(&config.ansiblex_bridges);
    }
    // Top bar: Wide search input + Go + Fit view + Hops + Alert range
    ui.horizontal(|ui| {
        let search_w = (ui.available_width() - 310.0).max(160.0);
        let r = ui.add(
            egui::TextEdit::singleline(&mut state.search_input)
                .desired_width(search_w)
                .hint_text("Search system name or ID..."),
        );
        if (ui.add(theme::slate_button("Go")).clicked()
            || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))))
            && !state.search_input.trim().is_empty()
        {
            let target = state.search_input.trim().to_string();
            state.focus_system_with_bridges(&target, &config.ansiblex_bridges);
        }
        if ui.add(theme::slate_button("Fit view")).clicked() {
            state.fit_view_requested = true;
        }
        ui.label(RichText::new("Hops:").color(theme::BONE_MUTED).small());
        if ui
            .add(egui::DragValue::new(&mut state.max_hops).range(1..=5))
            .changed()
        {
            config.map_max_hops = state.max_hops;
            state.rebuild_subgraph(&config.ansiblex_bridges);
        }
        ui.label(
            RichText::new(format!("Alert range: {} jumps", intel.alert_max_hops))
                .color(theme::BONE_MUTED)
                .small(),
        );
    });

    // Live system autocomplete suggestions
    if state.search_input.trim().len() >= 2 {
        let matches = eve_map().search_systems(state.search_input.trim(), 7);
        if !matches.is_empty()
            && !matches
                .iter()
                .any(|m| m.eq_ignore_ascii_case(state.search_input.trim()))
        {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Matches:").color(theme::BONE_MUTED).small());
                for sys in matches {
                    if ui.small_button(&sys).clicked() {
                        state.search_input = sys.clone();
                        state.focus_system_with_bridges(&sys, &config.ansiblex_bridges);
                    }
                }
            });
        }
    }

    // Right sidebar: system intel, route planner, Ansiblex bridges, legend
    egui::SidePanel::right("map_right_sidebar")
        .resizable(true)
        .default_width(276.0)
        .frame(egui::Frame::NONE.inner_margin(egui::Margin { left: 8, right: 0, top: 0, bottom: 0 }))
        .show_inside(ui, |ui| {
            ScrollArea::vertical().id_salt("map_sidebar_scroll").show(ui, |ui| {
            // 1. SYSTEM INTEL card (with jump distance from origin)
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
                    let dist_str = match eve_map().hop_distance(&state.center_system, &sys.name, 50) {
                        Some(0) => "LOCAL".to_string(),
                        Some(d) => format!("{} jump{}", d, if d == 1 { "" } else { "s" }),
                        None => "Unreachable".to_string(),
                    };
                    ui.label(
                        RichText::new(format!("Region: {}  ·  Distance: {}", sys.region, dist_str))
                            .color(theme::BONE_MUTED)
                            .small(),
                    );
                    if let Some(rep) = intel.active_threats.get(&sys.name) {
                        ui.label(
                            RichText::new(format!(
                                "⚠ {} (~{} hostiles): {}",
                                rep.threat_level.as_str(),
                                rep.pilot_count,
                                rep.raw_message
                            ))
                            .color(threat_overlay_color(rep.threat_level))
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
                ui.label(RichText::new("TACTICAL ROUTE PLANNER").color(theme::BONE_WHITE).small().strong());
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
                        if state.route_result.is_none() {
                            state.route_error = format!(
                                "No valid route from '{}' to '{}' under current avoidance/security constraints.",
                                state.center_system, state.dest_system
                            );
                        } else {
                            state.route_error.clear();
                            state.rebuild_subgraph(&config.ansiblex_bridges);
                            state.fit_view_requested = true;
                        }
                    }
                    if ui.add_sized(egui::vec2(60.0, 26.0), theme::slate_button("Clear")).clicked() {
                        state.route_result = None;
                        state.route_error.clear();
                        state.dest_system.clear();
                        state.rebuild_subgraph(&config.ansiblex_bridges);
                    }
                });

                if !state.route_error.is_empty() {
                    ui.label(RichText::new(&state.route_error).color(theme::CARTEL_ALERT).small());
                }

                let mut focus_hop: Option<String> = None;
                if let Some(ref route) = state.route_result {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "{} jumps (HS:{} LS:{} NS:{}) · Min {:.1} / Avg {:.2}",
                            route.total_jumps,
                            route.highsec_count,
                            route.lowsec_count,
                            route.nullsec_count,
                            route.min_sec,
                            route.avg_sec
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
                    state.selected_system = hop;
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
                        state.rebuild_subgraph(&config.ansiblex_bridges);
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
                    state.rebuild_subgraph(&config.ansiblex_bridges);
                }
            });

            // 3. Map legend card
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Map Legend").color(theme::BONE_WHITE).small().strong());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("● HS").color(theme::HUD_CYAN).small());
                    ui.label(RichText::new("● LS").color(theme::HUD_AMBER).small());
                    ui.label(RichText::new("● NS").color(theme::CARTEL_ALERT).small());
                });
                ui.label(RichText::new("◎ Gold: Origin · White: Dest · Purple: Waypoint").color(theme::BONE_IVORY).small());
                ui.label(RichText::new("— Purple: Route · Cyan: Ansiblex · ★ Intel Threat").color(theme::ROUTE_PURPLE).small());
            });
            });
        });

    // Left: Blackened-Metal 2D Stargate Bubble Graph Canvas
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show_inside(ui, |ui| {
            let canvas_h = (ui.available_height() - 22.0).max(200.0);
            let (rect, response) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), canvas_h),
                Sense::click_and_drag(),
            );

            // True bounding-box Fit View
            if state.fit_view_requested {
                state.fit_view_requested = false;
                if let Some(ref graph) = state.subgraph
                    && !graph.nodes.is_empty()
                {
                    let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
                    let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
                    for n in &graph.nodes {
                        min_x = min_x.min(n.x);
                        max_x = max_x.max(n.x);
                        min_y = min_y.min(n.y);
                        max_y = max_y.max(n.y);
                    }
                    let span_x = (max_x - min_x).max(60.0);
                    let span_y = (max_y - min_y).max(60.0);
                    let fit_zoom = ((rect.width() - 90.0) / span_x)
                        .min((rect.height() - 70.0) / span_y)
                        .clamp(0.25, 2.5);
                    let mid = Vec2::new((min_x + max_x) * 0.5, (min_y + max_y) * 0.5);
                    state.zoom = fit_zoom;
                    state.pan_offset = -mid * fit_zoom;
                }
            }

            if response.dragged() {
                state.pan_offset += response.drag_delta();
            }

            // Cursor-anchored scroll zoom
            if response.hovered() {
                let scroll = ui.input(|i| i.raw_scroll_delta.y);
                if scroll.abs() > 0.1 {
                    let old_zoom = state.zoom;
                    let new_zoom = (old_zoom * (1.0 + scroll * 0.0015)).clamp(0.25, 3.5);
                    if let Some(pointer) = ui.input(|i| i.pointer.hover_pos()) {
                        let cursor_rel = pointer - (rect.center() + state.pan_offset);
                        state.pan_offset -= cursor_rel * (new_zoom / old_zoom - 1.0);
                    }
                    state.zoom = new_zoom;
                }
            }

            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 4.0, theme::BLACKENED_METAL);
            painter.rect_stroke(
                rect,
                4.0,
                Stroke::new(1.0_f32, theme::BURNT_IRON_BORDER),
                egui::StrokeKind::Inside,
            );

            let center_screen = rect.center() + state.pan_offset;
            let (node_count, total_reachable, truncated) = state
                .subgraph
                .as_ref()
                .map(|g| (g.nodes.len(), g.total_reachable, g.truncated))
                .unwrap_or((0, 0, false));

            if let Some(graph) = state.subgraph.clone() {
                // Exact consecutive route edge set + origin/dest/waypoint lookup
                let mut consecutive_edges: HashSet<(String, String)> = HashSet::new();
                let mut route_waypoints: HashSet<String> = HashSet::new();
                let mut route_dest: Option<String> = None;
                if let Some(ref r) = state.route_result {
                    for pair in r.hops.windows(2) {
                        consecutive_edges.insert((pair[0].clone(), pair[1].clone()));
                        consecutive_edges.insert((pair[1].clone(), pair[0].clone()));
                    }
                    for h in &r.hops {
                        route_waypoints.insert(h.clone());
                    }
                    route_dest = r.hops.last().cloned();
                }

                // Stargate edges
                for &(u, v) in &graph.edges {
                    let nu = &graph.nodes[u];
                    let nv = &graph.nodes[v];
                    let pu = center_screen + Vec2::new(nu.x, nu.y) * state.zoom;
                    let pv = center_screen + Vec2::new(nv.x, nv.y) * state.zoom;
                    let on_route = consecutive_edges.contains(&(nu.name.clone(), nv.name.clone()));
                    let stroke = if on_route {
                        Stroke::new(2.6_f32, theme::ROUTE_PURPLE)
                    } else {
                        Stroke::new(0.8_f32, Color32::from_rgb(0x30, 0x38, 0x42))
                    };
                    painter.line_segment([pu, pv], stroke);
                }

                // Ansiblex jump bridge edges
                for &(u, v) in &graph.bridge_edges {
                    let nu = &graph.nodes[u];
                    let nv = &graph.nodes[v];
                    let pu = center_screen + Vec2::new(nu.x, nu.y) * state.zoom;
                    let pv = center_screen + Vec2::new(nv.x, nv.y) * state.zoom;
                    let on_route = consecutive_edges.contains(&(nu.name.clone(), nv.name.clone()));
                    let col = if on_route {
                        theme::ROUTE_PURPLE
                    } else {
                        theme::HUD_CYAN
                    };
                    painter.line_segment([pu, pv], Stroke::new(2.0_f32, col));
                }

                // Nodes with 5-tier severity stars & Origin/Destination/Waypoint rings
                let mut clicked_system: Option<String> = None;
                for node in &graph.nodes {
                    let pos: Pos2 = center_screen + Vec2::new(node.x, node.y) * state.zoom;
                    let is_center = node.system_id == graph.center_id;
                    let is_dest = route_dest.as_deref() == Some(node.name.as_str());
                    let is_waypoint = route_waypoints.contains(&node.name);
                    let threat = state.effective_threat(&node.name, intel);
                    let radius = if is_center || is_dest { 7.5 } else { 4.5 } * state.zoom.sqrt();

                    if let Some(lvl) = threat {
                        let tcol = threat_overlay_color(lvl);
                        draw_threat_star(&painter, pos, radius + 9.0, tcol);
                        painter.circle_stroke(pos, radius + 5.0, Stroke::new(1.8_f32, tcol));
                    }
                    if is_center {
                        painter.circle_stroke(
                            pos,
                            radius + 3.5,
                            Stroke::new(2.2_f32, Color32::from_rgb(0xFA, 0xCC, 0x15)),
                        );
                    } else if is_dest {
                        painter.circle_stroke(
                            pos,
                            radius + 3.5,
                            Stroke::new(2.2_f32, Color32::WHITE),
                        );
                    } else if is_waypoint {
                        painter.circle_stroke(
                            pos,
                            radius + 3.0,
                            Stroke::new(1.8_f32, theme::ROUTE_PURPLE),
                        );
                    }
                    painter.circle_filled(pos, radius, theme::security_color(node.security));
                    let lbl_col = threat
                        .map(threat_overlay_color)
                        .unwrap_or(theme::BONE_IVORY);
                    painter.text(
                        pos + Vec2::new(radius + 4.0, -5.0),
                        egui::Align2::LEFT_TOP,
                        &node.name,
                        FontId::proportional(10.0),
                        lbl_col,
                    );

                    if response.clicked()
                        && let Some(pointer) = response.interact_pointer_pos()
                        && pointer.distance(pos) <= radius + 8.0
                    {
                        clicked_system = Some(node.name.clone());
                    }
                }

                if let Some(sys) = clicked_system {
                    state.selected_system = sys;
                }
            }

            let footer = if truncated {
                format!(
                    "Showing {} of {} reachable systems within {} jumps (capped).",
                    node_count, total_reachable, state.max_hops
                )
            } else {
                format!("{} systems within {} jumps.", node_count, state.max_hops)
            };
            ui.label(RichText::new(footer).color(theme::BONE_MUTED).small());
        });
}
