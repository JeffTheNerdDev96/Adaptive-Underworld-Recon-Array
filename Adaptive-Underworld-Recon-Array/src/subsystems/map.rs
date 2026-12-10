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

//! Offline New Eden stargate graph (`eve_map.bin`), Dijkstra route planner with Ansiblex Jump Bridges, and force-directed 2D subgraph layout.

use crate::core::error_handler::{AuraErrorCode, log_diagnostic_error};
use crate::core::eve_data::SolarSystem;
use crate::core::fast_hash::FxHashMap;
use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::sync::OnceLock;

/// Maximum systems rendered in the local 2D bubble subgraph.
pub const MAX_SUBGRAPH_NODES: usize = 250;
const MAX_ROUTE_SUBGRAPH_NODES: usize = MAX_SUBGRAPH_NODES + 80;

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

#[derive(Debug, Clone, Copy)]
pub struct SystemView<'a> {
    pub name: &'a str,
    pub region: &'a str,
    pub security: f64,
}

struct CompactSystem {
    id: i64,
    name: String,
    name_lower: String,
    region_idx: u16,
    security: f64,
}

pub struct EveMap {
    regions: Vec<String>,
    systems: Vec<CompactSystem>,
    id_to_idx: FxHashMap<i64, u16>,
    sorted_name_indices: Vec<u32>,
    #[allow(dead_code)]
    multi_word_indices: Vec<u32>,
    adj_offsets: Vec<u32>,
    adj_neighbors: Vec<u16>,
}

static EVE_MAP: OnceLock<EveMap> = OnceLock::new();

pub fn eve_map() -> &'static EveMap {
    EVE_MAP.get_or_init(EveMap::build)
}

struct MapBinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> MapBinReader<'a> {
    fn new(data: &'a [u8]) -> Result<Self, &'static str> {
        if data.len() < 8 || &data[..8] != b"AURAMAP1" {
            return Err("invalid eve_map.bin magic header");
        }
        Ok(Self { data, pos: 8 })
    }

    fn read_exact(&mut self, len: usize) -> Result<&'a [u8], &'static str> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or("eve_map.bin offset overflow")?;
        if end > self.data.len() {
            return Err("unexpected EOF in eve_map.bin");
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u16(&mut self) -> Result<u16, &'static str> {
        let b = self.read_exact(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, &'static str> {
        let b = self.read_exact(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i64(&mut self) -> Result<i64, &'static str> {
        let b = self.read_exact(8)?;
        Ok(i64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_f64(&mut self) -> Result<f64, &'static str> {
        let b = self.read_exact(8)?;
        Ok(f64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_str_u16(&mut self) -> Result<String, &'static str> {
        let len = usize::from(self.read_u16()?);
        let bytes = self.read_exact(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| "invalid UTF-8 in eve_map.bin")
    }
}

fn map_bin_panic(err: &str) -> ! {
    log_diagnostic_error(AuraErrorCode::SdeIntegrityError, "eve_map.bin", err);
    panic!("Failed to decode embedded eve_map.bin: {}", err);
}

#[inline]
fn is_trim_punct(c: char) -> bool {
    matches!(
        c,
        '.' | ',' | ';' | ':' | '!' | '?' | '(' | ')' | '[' | ']' | '"' | '\''
    )
}

/// Strip EVE chat HTML `<url=...>Name</url>` tags and surrounding punctuation.
fn sanitize_system_query(raw: &str) -> Cow<'_, str> {
    if !raw.contains('<') {
        let trimmed = raw.trim().trim_matches(is_trim_punct).trim();
        return Cow::Borrowed(trimmed);
    }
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
    let cleaned = out.trim().trim_matches(is_trim_punct).trim().to_string();
    Cow::Owned(cleaned)
}

#[inline]
fn with_lower_ascii<R>(s: &str, f: impl FnOnce(&str) -> R) -> R {
    let bytes = s.as_bytes();
    if bytes.len() <= 128 && bytes.is_ascii() {
        let mut buf = [0u8; 128];
        for (dst, &src) in buf[..bytes.len()].iter_mut().zip(bytes) {
            *dst = src.to_ascii_lowercase();
        }
        if let Ok(lower) = std::str::from_utf8(&buf[..bytes.len()]) {
            return f(lower);
        }
    }
    let lower = s.to_lowercase();
    f(&lower)
}

impl EveMap {
    fn build() -> Self {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/eve_map.bin"));
        let mut r = MapBinReader::new(bytes).unwrap_or_else(|e| map_bin_panic(e));

        let region_count = usize::try_from(r.read_u32().unwrap_or_else(|e| map_bin_panic(e)))
            .unwrap_or_else(|_| map_bin_panic("region count overflow"));
        let mut regions = Vec::with_capacity(region_count);
        for _ in 0..region_count {
            regions.push(r.read_str_u16().unwrap_or_else(|e| map_bin_panic(e)));
        }

        let sys_count = usize::try_from(r.read_u32().unwrap_or_else(|e| map_bin_panic(e)))
            .unwrap_or_else(|_| map_bin_panic("system count overflow"));
        if sys_count > usize::from(u16::MAX) {
            map_bin_panic("system count exceeds u16 dense index range");
        }

        let mut systems = Vec::with_capacity(sys_count);
        let mut id_to_idx = FxHashMap::with_capacity_and_hasher(sys_count, Default::default());

        for idx in 0..sys_count {
            let id = r.read_i64().unwrap_or_else(|e| map_bin_panic(e));
            let region_idx = r.read_u16().unwrap_or_else(|e| map_bin_panic(e));
            if usize::from(region_idx) >= regions.len() {
                map_bin_panic("region index out of bounds");
            }
            let security = r.read_f64().unwrap_or_else(|e| map_bin_panic(e));
            let name = r.read_str_u16().unwrap_or_else(|e| map_bin_panic(e));
            let name_lower = r.read_str_u16().unwrap_or_else(|e| map_bin_panic(e));
            id_to_idx.insert(id, idx as u16);
            systems.push(CompactSystem {
                id,
                name,
                name_lower,
                region_idx,
                security,
            });
        }

        let mut sorted_name_indices = Vec::with_capacity(sys_count);
        for _ in 0..sys_count {
            let idx = r.read_u32().unwrap_or_else(|e| map_bin_panic(e));
            if idx as usize >= sys_count {
                map_bin_panic("sorted name index out of bounds");
            }
            sorted_name_indices.push(idx);
        }

        let multi_word_count = usize::try_from(r.read_u32().unwrap_or_else(|e| map_bin_panic(e)))
            .unwrap_or_else(|_| map_bin_panic("multi-word count overflow"));
        let mut multi_word_indices = Vec::with_capacity(multi_word_count);
        for _ in 0..multi_word_count {
            let idx = r.read_u32().unwrap_or_else(|e| map_bin_panic(e));
            if idx as usize >= sys_count {
                map_bin_panic("multi-word index out of bounds");
            }
            multi_word_indices.push(idx);
        }

        let mut adj_offsets = Vec::with_capacity(sys_count + 1);
        for _ in 0..=sys_count {
            adj_offsets.push(r.read_u32().unwrap_or_else(|e| map_bin_panic(e)));
        }

        let adj_neighbors_len = usize::try_from(r.read_u32().unwrap_or_else(|e| map_bin_panic(e)))
            .unwrap_or_else(|_| map_bin_panic("neighbor count overflow"));
        let mut adj_neighbors = Vec::with_capacity(adj_neighbors_len);
        for _ in 0..adj_neighbors_len {
            let nb = r.read_u32().unwrap_or_else(|e| map_bin_panic(e));
            if nb as usize >= sys_count {
                map_bin_panic("neighbor index out of bounds");
            }
            adj_neighbors.push(nb as u16);
        }

        regions.shrink_to_fit();
        systems.shrink_to_fit();
        id_to_idx.shrink_to_fit();
        sorted_name_indices.shrink_to_fit();
        multi_word_indices.shrink_to_fit();
        adj_offsets.shrink_to_fit();
        adj_neighbors.shrink_to_fit();

        Self {
            regions,
            systems,
            id_to_idx,
            sorted_name_indices,
            multi_word_indices,
            adj_offsets,
            adj_neighbors,
        }
    }

    pub fn system_count(&self) -> usize {
        self.systems.len()
    }

    #[inline]
    fn neighbors(&self, idx: usize) -> &[u16] {
        let start = self.adj_offsets[idx] as usize;
        let end = self.adj_offsets[idx + 1] as usize;
        &self.adj_neighbors[start..end]
    }

    #[inline]
    fn lookup_idx(&self, name: &str) -> Option<usize> {
        let clean = sanitize_system_query(name);
        if clean.is_empty() {
            return None;
        }
        if let Ok(id) = clean.parse::<i64>()
            && let Ok(abs_id) = i64::try_from(id.unsigned_abs())
            && let Some(&idx) = self.id_to_idx.get(&abs_id)
        {
            return Some(usize::from(idx));
        }
        with_lower_ascii(clean.as_ref(), |lower| {
            let pos = self
                .sorted_name_indices
                .binary_search_by(|&idx| self.systems[idx as usize].name_lower.as_str().cmp(lower))
                .ok()?;
            Some(self.sorted_name_indices[pos] as usize)
        })
    }

    /// Return the dense system index for O(1) lookup into `hop_distances_from()` arrays.
    pub fn system_index(&self, name: &str) -> Option<usize> {
        self.lookup_idx(name)
    }

    /// Resolve a solar system by name, HTML-wrapped EVE link, or numeric `solarSystemID`.
    pub fn lookup_id(&self, name: &str) -> Option<i64> {
        let idx = self.lookup_idx(name)?;
        Some(self.systems[idx].id)
    }

    pub fn lookup_system(&self, name: &str) -> Option<(i64, SolarSystem)> {
        let idx = self.lookup_idx(name)?;
        let sys = &self.systems[idx];
        Some((
            sys.id,
            SolarSystem {
                name: sys.name.clone(),
                region: self.regions[usize::from(sys.region_idx)].clone(),
                security: sys.security,
            },
        ))
    }

    pub fn lookup_system_view(&self, name: &str) -> Option<(i64, SystemView<'_>)> {
        let idx = self.lookup_idx(name)?;
        let sys = &self.systems[idx];
        Some((
            sys.id,
            SystemView {
                name: &sys.name,
                region: &self.regions[usize::from(sys.region_idx)],
                security: sys.security,
            },
        ))
    }

    pub fn lookup_system_name(&self, name: &str) -> Option<(i64, &str)> {
        let idx = self.lookup_idx(name)?;
        let sys = &self.systems[idx];
        Some((sys.id, sys.name.as_str()))
    }

    pub fn system_name(&self, id: i64) -> Option<&str> {
        let &idx = self.id_to_idx.get(&id)?;
        Some(self.systems[usize::from(idx)].name.as_str())
    }

    pub fn search_systems(&self, query: &str, limit: usize) -> Vec<String> {
        if limit == 0 {
            return Vec::new();
        }
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        with_lower_ascii(trimmed, |q| {
            let start = self
                .sorted_name_indices
                .partition_point(|&idx| self.systems[idx as usize].name_lower.as_str() < q);

            let mut prefix_matches: Vec<&str> = Vec::new();
            for &idx in &self.sorted_name_indices[start..] {
                let sys = &self.systems[idx as usize];
                if sys.name_lower.starts_with(q) {
                    prefix_matches.push(sys.name.as_str());
                } else {
                    break;
                }
            }
            prefix_matches.sort_unstable();

            if prefix_matches.len() < limit {
                let mut substr_matches: Vec<&str> = Vec::new();
                for sys in &self.systems {
                    if !sys.name_lower.starts_with(q) && sys.name_lower.contains(q) {
                        substr_matches.push(sys.name.as_str());
                    }
                }
                substr_matches.sort_unstable();
                let remaining = limit - prefix_matches.len();
                prefix_matches.extend(substr_matches.into_iter().take(remaining));
            } else {
                prefix_matches.truncate(limit);
            }

            prefix_matches.into_iter().map(str::to_owned).collect()
        })
    }

    /// Shortest hop distance between two systems (BFS).
    pub fn hop_distance(&self, from_name: &str, to_name: &str, max_hops: usize) -> Option<usize> {
        let start = self.lookup_idx(from_name)?;
        let goal = self.lookup_idx(to_name)?;
        if start == goal {
            return Some(0);
        }
        if max_hops == 0 {
            return None;
        }
        let mut visited = vec![false; self.systems.len()];
        let mut queue = VecDeque::new();
        visited[start] = true;
        queue.push_back((start, 0usize));

        while let Some((curr, dist)) = queue.pop_front() {
            if dist >= max_hops {
                continue;
            }
            let next_dist = dist + 1;
            for &nxt_u16 in self.neighbors(curr) {
                let nxt = usize::from(nxt_u16);
                if nxt == goal {
                    return Some(next_dist);
                }
                if !visited[nxt] {
                    visited[nxt] = true;
                    if next_dist < max_hops {
                        queue.push_back((nxt, next_dist));
                    }
                }
            }
        }
        None
    }

    /// Single-source BFS returning dense hop distances (`u8::MAX` = unreachable or > `max_hops`).
    pub fn hop_distances_from(&self, origin: &str, max_hops: usize) -> Vec<u8> {
        let mut dists = vec![u8::MAX; self.systems.len()];
        let Some(start) = self.lookup_idx(origin) else {
            return dists;
        };
        let clamped_max = max_hops.min(usize::from(u8::MAX - 1)) as u8;
        dists[start] = 0;
        if clamped_max == 0 {
            return dists;
        }
        let mut queue = VecDeque::with_capacity(256);
        queue.push_back((start as u16, 0u8));

        while let Some((curr_u16, d)) = queue.pop_front() {
            if d >= clamped_max {
                continue;
            }
            let next_d = d + 1;
            for &nxt_u16 in self.neighbors(usize::from(curr_u16)) {
                let nxt = usize::from(nxt_u16);
                if dists[nxt] == u8::MAX {
                    dists[nxt] = next_d;
                    if next_d < clamped_max {
                        queue.push_back((nxt_u16, next_d));
                    }
                }
            }
        }
        dists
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
        let start = self.lookup_idx(origin)?;
        let goal = self.lookup_idx(destination)?;
        let n = self.systems.len();

        if start == goal {
            let sys = &self.systems[start];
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

        let mut avoided_mask = vec![false; n];
        for s in avoided {
            if let Some(idx) = self.lookup_idx(s)
                && idx != start
                && idx != goal
            {
                avoided_mask[idx] = true;
            }
        }

        let mut extra_adj: FxHashMap<u16, Vec<u16>> = FxHashMap::default();
        for (a, b) in bridges {
            if let (Some(ia), Some(ib)) = (self.lookup_idx(a), self.lookup_idx(b)) {
                extra_adj.entry(ia as u16).or_default().push(ib as u16);
                extra_adj.entry(ib as u16).or_default().push(ia as u16);
            }
        }

        let mut dist = vec![u64::MAX; n];
        let mut parent = vec![u32::MAX; n];
        let mut heap: BinaryHeap<Reverse<(u64, u16)>> = BinaryHeap::new();

        dist[start] = 0;
        heap.push(Reverse((0, start as u16)));

        while let Some(Reverse((cost, curr_u16))) = heap.pop() {
            let curr = usize::from(curr_u16);
            if curr == goal {
                break;
            }
            if cost > dist[curr] {
                continue;
            }
            let gate_neighbors = self.neighbors(curr);
            let bridge_neighbors = extra_adj.get(&curr_u16).map(Vec::as_slice).unwrap_or(&[]);
            for &nxt_u16 in gate_neighbors.iter().chain(bridge_neighbors.iter()) {
                let nxt = usize::from(nxt_u16);
                if avoided_mask[nxt] {
                    continue;
                }
                let sec = self.systems[nxt].security;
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
                if next_cost < dist[nxt] {
                    dist[nxt] = next_cost;
                    parent[nxt] = curr as u32;
                    heap.push(Reverse((next_cost, nxt_u16)));
                }
            }
        }

        if parent[goal] == u32::MAX {
            return None;
        }

        let mut path_indices = vec![goal];
        let mut cur = goal;
        while parent[cur] != u32::MAX {
            let p = parent[cur] as usize;
            path_indices.push(p);
            cur = p;
            if cur == start {
                break;
            }
        }
        path_indices.reverse();

        let mut hops = Vec::with_capacity(path_indices.len());
        let mut high = 0;
        let mut low = 0;
        let mut null = 0;
        let mut min_sec = f64::INFINITY;
        let mut sum_sec = 0.0f64;
        for idx in path_indices {
            let sys = &self.systems[idx];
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
        let len_f = hops.len().max(1) as f64;
        Some(RouteResult {
            origin: hops.first().cloned().unwrap_or_default(),
            destination: hops.last().cloned().unwrap_or_default(),
            total_jumps: hops.len().saturating_sub(1),
            hops,
            highsec_count: high,
            lowsec_count: low,
            nullsec_count: null,
            min_sec: if min_sec.is_finite() { min_sec } else { 0.0 },
            avg_sec: sum_sec / len_f,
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
        let center_idx = self.lookup_idx(center_name)?;
        let center_id = self.systems[center_idx].id;
        let clamped_hops = max_hops.clamp(1, 5);

        let mut hop_map: FxHashMap<usize, usize> =
            FxHashMap::with_capacity_and_hasher(MAX_SUBGRAPH_NODES, Default::default());
        let mut queue = VecDeque::with_capacity(MAX_SUBGRAPH_NODES);
        let mut reachable_seen = vec![false; self.systems.len()];
        let mut total_reachable = 1usize;
        hop_map.insert(center_idx, 0);
        reachable_seen[center_idx] = true;
        queue.push_back((center_idx, 0usize));

        while let Some((curr, d)) = queue.pop_front() {
            if d >= clamped_hops {
                continue;
            }
            for &nxt_u16 in self.neighbors(curr) {
                let nxt = usize::from(nxt_u16);
                if !reachable_seen[nxt] {
                    reachable_seen[nxt] = true;
                    total_reachable += 1;
                }
                if !hop_map.contains_key(&nxt) && hop_map.len() < MAX_SUBGRAPH_NODES {
                    hop_map.insert(nxt, d + 1);
                    queue.push_back((nxt, d + 1));
                }
            }
        }
        let truncated = total_reachable > hop_map.len();

        // Inject active route systems up to hard node cap to prevent O(N^2) stalls on adversarial inputs
        let mut max_ring = clamped_hops;
        for (idx, hop_name) in route_hops.iter().enumerate() {
            if hop_map.len() >= MAX_ROUTE_SUBGRAPH_NODES {
                break;
            }
            if let Some(sys_idx) = self.lookup_idx(hop_name) {
                hop_map.entry(sys_idx).or_insert_with(|| {
                    let r = idx.max(1);
                    if r > max_ring {
                        max_ring = r;
                    }
                    r
                });
            }
        }

        let mut nodes: Vec<MapNodeLayout> = Vec::with_capacity(hop_map.len());
        let mut node_idx_by_sys: HashMap<usize, usize> = HashMap::with_capacity(hop_map.len());

        let mut by_ring: HashMap<usize, Vec<(i64, usize)>> = HashMap::new();
        for (&sys_idx, &h) in &hop_map {
            by_ring
                .entry(h)
                .or_default()
                .push((self.systems[sys_idx].id, sys_idx));
        }
        for ring in by_ring.values_mut() {
            ring.sort_unstable_by_key(|&(id, _)| id);
        }

        for h in 0..=max_ring {
            if let Some(ring) = by_ring.get(&h) {
                let count = ring.len().max(1);
                let radius = (h as f32) * 95.0;
                for (i, &(id, sys_idx)) in ring.iter().enumerate() {
                    let angle = (i as f32 / count as f32) * std::f32::consts::TAU;
                    let (x, y) = if h == 0 {
                        (0.0, 0.0)
                    } else {
                        (radius * angle.cos(), radius * angle.sin())
                    };
                    let sys = &self.systems[sys_idx];
                    let node_idx = nodes.len();
                    node_idx_by_sys.insert(sys_idx, node_idx);
                    nodes.push(MapNodeLayout {
                        system_id: id,
                        name: sys.name.clone(),
                        region: self.regions[usize::from(sys.region_idx)].clone(),
                        security: sys.security,
                        hops_from_center: h,
                        x,
                        y,
                    });
                }
            }
        }

        let mut edges = Vec::new();
        let mut seen_edges = HashSet::new();
        for (&sys_idx, &u) in &node_idx_by_sys {
            for &nb_u16 in self.neighbors(sys_idx) {
                let nb = usize::from(nb_u16);
                if let Some(&v) = node_idx_by_sys.get(&nb) {
                    let key = if u < v { (u, v) } else { (v, u) };
                    if seen_edges.insert(key) {
                        edges.push(key);
                    }
                }
            }
        }

        // Add Ansiblex bridge edges when both endpoints are in the visible subgraph
        let mut bridge_edges = Vec::new();
        let mut seen_bridges = HashSet::new();
        for (a, b) in bridges {
            if let (Some(ia), Some(ib)) = (self.lookup_idx(a), self.lookup_idx(b))
                && let (Some(&u), Some(&v)) = (node_idx_by_sys.get(&ia), node_idx_by_sys.get(&ib))
            {
                let key = if u < v { (u, v) } else { (v, u) };
                if seen_bridges.insert(key) {
                    bridge_edges.push(key);
                }
            }
        }

        // Fast symmetric Fruchterman-Reingold iterations using flat f32 position arrays
        let n = nodes.len();
        if n > 2 {
            let mut pos_x: Vec<f32> = nodes.iter().map(|node| node.x).collect();
            let mut pos_y: Vec<f32> = nodes.iter().map(|node| node.y).collect();
            let mut fx = vec![0.0f32; n];
            let mut fy = vec![0.0f32; n];
            let ideal_len = 85.0f32;
            let k_rep = ideal_len * ideal_len * 0.65;
            let k_att = 1.0 / (ideal_len * 1.4);

            for iter in 0..45 {
                fx.fill(0.0);
                fy.fill(0.0);
                for i in 0..n {
                    let xi = pos_x[i];
                    let yi = pos_y[i];
                    for j in (i + 1)..n {
                        let dx = xi - pos_x[j];
                        let dy = yi - pos_y[j];
                        let dist_sq = (dx * dx + dy * dy).max(16.0);
                        let inv_dist = dist_sq.sqrt().recip();
                        let force = k_rep / dist_sq;
                        let ux = dx * inv_dist * force;
                        let uy = dy * inv_dist * force;
                        fx[i] += ux;
                        fy[i] += uy;
                        fx[j] -= ux;
                        fy[j] -= uy;
                    }
                }
                for &(u, v) in edges.iter().chain(bridge_edges.iter()) {
                    let dx = pos_x[v] - pos_x[u];
                    let dy = pos_y[v] - pos_y[u];
                    let dist = (dx * dx + dy * dy).sqrt().max(1.0);
                    let force = (dist - ideal_len) * k_att;
                    let ux = (dx / dist) * force;
                    let uy = (dy / dist) * force;
                    fx[u] += ux;
                    fy[u] += uy;
                    fx[v] -= ux;
                    fy[v] -= uy;
                }
                let temp = 18.0 * (1.0 - iter as f32 / 48.0);
                let mut max_step_sq = 0.0f32;
                for i in 0..n {
                    if nodes[i].system_id == center_id {
                        pos_x[i] = 0.0;
                        pos_y[i] = 0.0;
                        continue;
                    }
                    let disp = (fx[i] * fx[i] + fy[i] * fy[i]).sqrt().max(0.001);
                    let step = disp.min(temp);
                    let dx = (fx[i] / disp) * step;
                    let dy = (fy[i] / disp) * step;
                    pos_x[i] += dx;
                    pos_y[i] += dy;
                    let step_sq = dx * dx + dy * dy;
                    if step_sq > max_step_sq {
                        max_step_sq = step_sq;
                    }
                }
                if iter > 0 && max_step_sq < 0.25 * 0.25 {
                    break;
                }
            }

            for (i, node) in nodes.iter_mut().enumerate() {
                node.x = pos_x[i];
                node.y = pos_y[i];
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
