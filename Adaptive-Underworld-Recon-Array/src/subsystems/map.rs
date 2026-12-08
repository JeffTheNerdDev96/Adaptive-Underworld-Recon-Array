// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Offline New Eden Stargate Graph, Dijkstra Route Planner (with avoidance,
// security preferences, & Ansiblex Jump Bridges), BFS Hop Distance, Route-Merged
// 250-Node Subgraph Builder, and Symmetric Force Layout (100% Pure Rust).

//! Offline New Eden stargate graph (`eve_map.json`), Dijkstra route planner with Ansiblex Jump Bridges, and force-directed 2D subgraph layout.

use crate::core::eve_data::{SolarSystem, eve_data};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::OnceLock;

/// Maximum systems rendered in the local 2D bubble subgraph.
pub const MAX_SUBGRAPH_NODES: usize = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteMode {
    Shortest,
    PreferHighsec,
    AvoidLowNull,
}

#[derive(Debug, Clone)]
pub struct RouteResult {
    pub origin: String,
    pub destination: String,
    pub hops: Vec<String>,
    pub total_jumps: usize,
    pub highsec_count: usize,
    pub lowsec_count: usize,
    pub nullsec_count: usize,
    pub min_sec: f64,
    pub avg_sec: f64,
}

#[derive(Debug, Clone)]
pub struct MapNodeLayout {
    pub system_id: i64,
    pub name: String,
    pub region: String,
    pub security: f64,
    pub hops_from_center: usize,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone)]
pub struct LocalSubgraph {
    pub center_id: i64,
    pub nodes: Vec<MapNodeLayout>,
    pub edges: Vec<(usize, usize)>,
    pub bridge_edges: Vec<(usize, usize)>,
    pub total_reachable: usize,
    pub truncated: bool,
}

pub struct EveMap {
    pub systems_by_id: HashMap<i64, SolarSystem>,
    pub id_by_name_lower: HashMap<String, i64>,
    pub adjacency: HashMap<i64, Vec<i64>>,
    pub multi_word_names_lower: Vec<(String, String)>, // (lower, canonical), sorted by len desc
}

static EVE_MAP: OnceLock<EveMap> = OnceLock::new();

pub fn eve_map() -> &'static EveMap {
    EVE_MAP.get_or_init(EveMap::build)
}

/// Strip EVE chat HTML `<url=...>Name</url>` tags and surrounding punctuation.
fn sanitize_system_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.trim()
        .trim_matches(|c: char| {
            matches!(
                c,
                '.' | ',' | ';' | ':' | '!' | '?' | '(' | ')' | '[' | ']' | '"' | '\''
            )
        })
        .trim()
        .to_string()
}

impl EveMap {
    fn build() -> Self {
        let raw = &eve_data().map_raw;
        let mut systems_by_id = HashMap::with_capacity(raw.systems.len());
        let mut id_by_name_lower = HashMap::with_capacity(raw.systems.len());
        let mut multi_word_names_lower = Vec::new();

        for (id_str, sys) in &raw.systems {
            if let Ok(id) = id_str.parse::<i64>() {
                let lower = sys.name.to_lowercase();
                if sys.name.contains(' ') {
                    multi_word_names_lower.push((lower.clone(), sys.name.clone()));
                }
                id_by_name_lower.insert(lower, id);
                systems_by_id.insert(id, sys.clone());
            }
        }
        multi_word_names_lower.sort_by_key(|a| std::cmp::Reverse(a.0.len()));

        let mut adjacency: HashMap<i64, Vec<i64>> = HashMap::with_capacity(systems_by_id.len());
        for &[a, b] in &raw.jumps {
            adjacency.entry(a).or_default().push(b);
            adjacency.entry(b).or_default().push(a);
        }

        Self {
            systems_by_id,
            id_by_name_lower,
            adjacency,
            multi_word_names_lower,
        }
    }

    /// Resolve a solar system by name, HTML-wrapped EVE link, or numeric `solarSystemID`.
    pub fn lookup_id(&self, name: &str) -> Option<i64> {
        let clean = sanitize_system_query(name);
        if clean.is_empty() {
            return None;
        }
        if let Ok(id) = clean.parse::<i64>() {
            let abs_id = id.abs();
            if self.systems_by_id.contains_key(&abs_id) {
                return Some(abs_id);
            }
        }
        self.id_by_name_lower.get(&clean.to_lowercase()).copied()
    }

    pub fn lookup_system(&self, name: &str) -> Option<(i64, &SolarSystem)> {
        let id = self.lookup_id(name)?;
        self.systems_by_id.get(&id).map(|s| (id, s))
    }

    pub fn system_name(&self, id: i64) -> Option<&str> {
        self.systems_by_id.get(&id).map(|s| s.name.as_str())
    }

    pub fn search_systems(&self, query: &str, limit: usize) -> Vec<String> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let mut prefix_matches = Vec::new();
        let mut substr_matches = Vec::new();
        for sys in self.systems_by_id.values() {
            let low = sys.name.to_lowercase();
            if low.starts_with(&q) {
                prefix_matches.push(sys.name.clone());
            } else if low.contains(&q) {
                substr_matches.push(sys.name.clone());
            }
        }
        prefix_matches.sort();
        substr_matches.sort();
        prefix_matches.extend(substr_matches);
        prefix_matches.truncate(limit);
        prefix_matches
    }

    /// Shortest hop distance between two systems (BFS).
    pub fn hop_distance(&self, from_name: &str, to_name: &str, max_hops: usize) -> Option<usize> {
        let start = self.lookup_id(from_name)?;
        let goal = self.lookup_id(to_name)?;
        if start == goal {
            return Some(0);
        }
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        visited.insert(start);
        queue.push_back((start, 0usize));

        while let Some((curr, dist)) = queue.pop_front() {
            if dist >= max_hops {
                continue;
            }
            if let Some(neighbors) = self.adjacency.get(&curr) {
                for &nxt in neighbors {
                    if nxt == goal {
                        return Some(dist + 1);
                    }
                    if visited.insert(nxt) {
                        queue.push_back((nxt, dist + 1));
                    }
                }
            }
        }
        None
    }

    /// Route planner with avoidance list and security preference.
    pub fn find_route(
        &self,
        origin: &str,
        destination: &str,
        avoided: &[String],
        mode: RouteMode,
    ) -> Option<RouteResult> {
        self.find_route_with_bridges(origin, destination, avoided, &[], mode)
    }

    /// Route planner supporting custom bidirectional Ansiblex Jump Bridges.
    pub fn find_route_with_bridges(
        &self,
        origin: &str,
        destination: &str,
        avoided: &[String],
        bridges: &[(String, String)],
        mode: RouteMode,
    ) -> Option<RouteResult> {
        let start = self.lookup_id(origin)?;
        let goal = self.lookup_id(destination)?;
        let avoided_ids: HashSet<i64> = avoided
            .iter()
            .filter_map(|s| self.lookup_id(s))
            .filter(|&id| id != start && id != goal)
            .collect();

        let mut extra_adj: HashMap<i64, Vec<i64>> = HashMap::new();
        for (a, b) in bridges {
            if let (Some(id_a), Some(id_b)) = (self.lookup_id(a), self.lookup_id(b)) {
                extra_adj.entry(id_a).or_default().push(id_b);
                extra_adj.entry(id_b).or_default().push(id_a);
            }
        }

        if start == goal {
            let sys = self.systems_by_id.get(&start)?;
            return Some(RouteResult {
                origin: sys.name.clone(),
                destination: sys.name.clone(),
                hops: vec![sys.name.clone()],
                total_jumps: 0,
                highsec_count: usize::from(sys.security >= 0.45),
                lowsec_count: usize::from(sys.security > 0.0 && sys.security < 0.45),
                nullsec_count: usize::from(sys.security <= 0.0),
                min_sec: sys.security,
                avg_sec: sys.security,
            });
        }

        use std::cmp::Reverse;
        use std::collections::BinaryHeap;

        let mut dist: HashMap<i64, u64> = HashMap::new();
        let mut parent: HashMap<i64, i64> = HashMap::new();
        let mut heap: BinaryHeap<Reverse<(u64, i64)>> = BinaryHeap::new();

        dist.insert(start, 0);
        heap.push(Reverse((0, start)));

        while let Some(Reverse((cost, curr))) = heap.pop() {
            if curr == goal {
                break;
            }
            if cost > *dist.get(&curr).unwrap_or(&u64::MAX) {
                continue;
            }
            let gate_neighbors = self
                .adjacency
                .get(&curr)
                .map(|v| v.as_slice())
                .unwrap_or(&[]);
            let bridge_neighbors = extra_adj.get(&curr).map(|v| v.as_slice()).unwrap_or(&[]);
            for &nxt in gate_neighbors.iter().chain(bridge_neighbors.iter()) {
                if avoided_ids.contains(&nxt) {
                    continue;
                }
                let sec = self
                    .systems_by_id
                    .get(&nxt)
                    .map(|s| s.security)
                    .unwrap_or(0.0);
                let edge_cost: u64 = match mode {
                    RouteMode::Shortest => 1,
                    RouteMode::PreferHighsec => {
                        if sec >= 0.45 {
                            1
                        } else if sec > 0.0 {
                            25
                        } else {
                            60
                        }
                    }
                    RouteMode::AvoidLowNull => {
                        if nxt != goal && sec < 0.45 {
                            continue;
                        }
                        1
                    }
                };
                let next_cost = cost.saturating_add(edge_cost);
                if next_cost < *dist.get(&nxt).unwrap_or(&u64::MAX) {
                    dist.insert(nxt, next_cost);
                    parent.insert(nxt, curr);
                    heap.push(Reverse((next_cost, nxt)));
                }
            }
        }

        if !parent.contains_key(&goal) {
            return None;
        }

        let mut path_ids = vec![goal];
        let mut cur = goal;
        while let Some(&p) = parent.get(&cur) {
            path_ids.push(p);
            cur = p;
            if cur == start {
                break;
            }
        }
        path_ids.reverse();

        let mut hops = Vec::with_capacity(path_ids.len());
        let mut high = 0;
        let mut low = 0;
        let mut null = 0;
        let mut min_sec = f64::INFINITY;
        let mut sum_sec = 0.0f64;
        for id in &path_ids {
            if let Some(sys) = self.systems_by_id.get(id) {
                hops.push(sys.name.clone());
                min_sec = min_sec.min(sys.security);
                sum_sec += sys.security;
                if sys.security >= 0.45 {
                    high += 1;
                } else if sys.security > 0.0 {
                    low += 1;
                } else {
                    null += 1;
                }
            }
        }
        let n = hops.len().max(1) as f64;
        Some(RouteResult {
            origin: hops.first().cloned().unwrap_or_default(),
            destination: hops.last().cloned().unwrap_or_default(),
            total_jumps: hops.len().saturating_sub(1),
            hops,
            highsec_count: high,
            lowsec_count: low,
            nullsec_count: null,
            min_sec: if min_sec.is_finite() { min_sec } else { 0.0 },
            avg_sec: sum_sec / n,
        })
    }

    /// Build a hop-limited subgraph around `center_name` (up to `MAX_SUBGRAPH_NODES`).
    pub fn build_local_subgraph(
        &self,
        center_name: &str,
        max_hops: usize,
    ) -> Option<LocalSubgraph> {
        self.build_subgraph_with_route(center_name, max_hops, &[], &[])
    }

    /// Build a hop-limited subgraph around `center_name` AND merge any active route nodes,
    /// consecutive route edges, and Ansiblex Jump Bridge edges so full routes are always visible.
    pub fn build_subgraph_with_route(
        &self,
        center_name: &str,
        max_hops: usize,
        route_hops: &[String],
        bridges: &[(String, String)],
    ) -> Option<LocalSubgraph> {
        let center_id = self.lookup_id(center_name)?;
        let clamped_hops = max_hops.clamp(1, 5);

        let mut hop_map: HashMap<i64, usize> = HashMap::new();
        let mut queue = VecDeque::new();
        let mut all_reachable: HashSet<i64> = HashSet::new();
        hop_map.insert(center_id, 0);
        all_reachable.insert(center_id);
        queue.push_back((center_id, 0usize));

        while let Some((curr, d)) = queue.pop_front() {
            if d >= clamped_hops {
                continue;
            }
            if let Some(neighbors) = self.adjacency.get(&curr) {
                for &nxt in neighbors {
                    all_reachable.insert(nxt);
                    if !hop_map.contains_key(&nxt) && hop_map.len() < MAX_SUBGRAPH_NODES {
                        hop_map.insert(nxt, d + 1);
                        queue.push_back((nxt, d + 1));
                    }
                }
            }
        }
        let total_reachable = all_reachable.len();
        let truncated = total_reachable > hop_map.len();

        // Inject every active route system (even hops beyond `max_hops`)
        let mut max_ring = clamped_hops;
        for (idx, hop_name) in route_hops.iter().enumerate() {
            if let Some(id) = self.lookup_id(hop_name) {
                hop_map.entry(id).or_insert_with(|| {
                    let r = idx.max(1);
                    if r > max_ring {
                        max_ring = r;
                    }
                    r
                });
            }
        }

        let mut nodes: Vec<MapNodeLayout> = Vec::with_capacity(hop_map.len());
        let mut idx_by_id: HashMap<i64, usize> = HashMap::with_capacity(hop_map.len());

        let mut by_ring: HashMap<usize, Vec<i64>> = HashMap::new();
        for (&id, &h) in &hop_map {
            by_ring.entry(h).or_default().push(id);
        }
        for ring in by_ring.values_mut() {
            ring.sort();
        }

        for h in 0..=max_ring {
            if let Some(ring) = by_ring.get(&h) {
                let count = ring.len().max(1);
                let radius = (h as f32) * 95.0;
                for (i, &id) in ring.iter().enumerate() {
                    let angle = (i as f32 / count as f32) * std::f32::consts::TAU;
                    let (x, y) = if h == 0 {
                        (0.0, 0.0)
                    } else {
                        (radius * angle.cos(), radius * angle.sin())
                    };
                    if let Some(sys) = self.systems_by_id.get(&id) {
                        let idx = nodes.len();
                        idx_by_id.insert(id, idx);
                        nodes.push(MapNodeLayout {
                            system_id: id,
                            name: sys.name.clone(),
                            region: sys.region.clone(),
                            security: sys.security,
                            hops_from_center: h,
                            x,
                            y,
                        });
                    }
                }
            }
        }

        let mut edges = Vec::new();
        let mut seen_edges = HashSet::new();
        for (&id, &u) in &idx_by_id {
            if let Some(neighbors) = self.adjacency.get(&id) {
                for &nb in neighbors {
                    if let Some(&v) = idx_by_id.get(&nb) {
                        let key = if u < v { (u, v) } else { (v, u) };
                        if seen_edges.insert(key) {
                            edges.push(key);
                        }
                    }
                }
            }
        }

        // Add Ansiblex bridge edges when both endpoints are in the visible subgraph
        let mut bridge_edges = Vec::new();
        let mut seen_bridges = HashSet::new();
        for (a, b) in bridges {
            if let (Some(id_a), Some(id_b)) = (self.lookup_id(a), self.lookup_id(b))
                && let (Some(&u), Some(&v)) = (idx_by_id.get(&id_a), idx_by_id.get(&id_b))
            {
                let key = if u < v { (u, v) } else { (v, u) };
                if seen_bridges.insert(key) {
                    bridge_edges.push(key);
                }
            }
        }

        // Fast symmetric Fruchterman-Reingold iterations (pins center at 0,0)
        let n = nodes.len();
        if n > 2 {
            let mut fx = vec![0.0f32; n];
            let mut fy = vec![0.0f32; n];
            let ideal_len = 85.0f32;
            let k_rep = ideal_len * ideal_len * 0.65;
            let k_att = 1.0 / (ideal_len * 1.4);

            for iter in 0..45 {
                fx.fill(0.0);
                fy.fill(0.0);
                for i in 0..n {
                    for j in (i + 1)..n {
                        let dx = nodes[i].x - nodes[j].x;
                        let dy = nodes[i].y - nodes[j].y;
                        let dist_sq = (dx * dx + dy * dy).max(16.0);
                        let dist = dist_sq.sqrt();
                        let force = k_rep / dist_sq;
                        let ux = dx / dist * force;
                        let uy = dy / dist * force;
                        fx[i] += ux;
                        fy[i] += uy;
                        fx[j] -= ux;
                        fy[j] -= uy;
                    }
                }
                for &(u, v) in edges.iter().chain(bridge_edges.iter()) {
                    let dx = nodes[v].x - nodes[u].x;
                    let dy = nodes[v].y - nodes[u].y;
                    let dist = (dx * dx + dy * dy).sqrt().max(1.0);
                    let force = (dist - ideal_len) * k_att;
                    let ux = dx / dist * force;
                    let uy = dy / dist * force;
                    fx[u] += ux;
                    fy[u] += uy;
                    fx[v] -= ux;
                    fy[v] -= uy;
                }
                let temp = 18.0 * (1.0 - iter as f32 / 48.0);
                for i in 0..n {
                    if nodes[i].system_id == center_id {
                        nodes[i].x = 0.0;
                        nodes[i].y = 0.0;
                        continue;
                    }
                    let disp = (fx[i] * fx[i] + fy[i] * fy[i]).sqrt().max(0.001);
                    let step = disp.min(temp);
                    nodes[i].x += (fx[i] / disp) * step;
                    nodes[i].y += (fy[i] / disp) * step;
                }
            }
        }

        Some(LocalSubgraph {
            center_id,
            nodes,
            edges,
            bridge_edges,
            total_reachable,
            truncated,
        })
    }
}
