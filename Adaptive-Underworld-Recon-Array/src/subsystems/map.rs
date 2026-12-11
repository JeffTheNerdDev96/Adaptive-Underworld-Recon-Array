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
/// Hard cap on total subgraph nodes when active route hops are merged in.
const MAX_ROUTE_SUBGRAPH_NODES: usize = MAX_SUBGRAPH_NODES + 80;

/// Security-weighting strategy used by the Dijkstra route planner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteMode {
    /// Minimize total jump count regardless of security status.
    Shortest,
    /// Strongly penalize low-sec and null-sec hops while still allowing them if needed.
    PreferHighsec,
    /// Reject intermediate low-sec and null-sec systems completely.
    AvoidLowNull,
}

/// Planned route summary returned by [`EveMap::find_route`] and [`EveMap::find_route_with_bridges`].
#[derive(Debug, Clone)]
pub struct RouteResult {
    /// Name of the origin solar system.
    pub origin: String,
    /// Name of the destination solar system.
    pub destination: String,
    /// Ordered list of system names along the route, inclusive of origin and destination.
    pub hops: Vec<String>,
    /// Number of stargate or jump-bridge transitions (`hops.len() - 1`).
    pub total_jumps: usize,
    /// Number of high-sec systems (`security >= 0.45`) visited.
    pub highsec_count: usize,
    /// Number of low-sec systems (`0.0 < security < 0.45`) visited.
    pub lowsec_count: usize,
    /// Number of null-sec systems (`security <= 0.0`) visited.
    pub nullsec_count: usize,
    /// Minimum security status encountered along the route.
    pub min_sec: f64,
    /// Arithmetic mean security status across all systems in the route.
    pub avg_sec: f64,
}

/// Positioned node in a 2D local tactical subgraph layout.
#[derive(Debug, Clone)]
pub struct MapNodeLayout {
    /// EVE Online `solarSystemID`.
    pub system_id: i64,
    /// Canonical solar system name.
    pub name: String,
    /// Region name containing this solar system.
    pub region: String,
    /// True security status (`-1.0` to `1.0`).
    pub security: f64,
    /// Hop ring distance from the subgraph center.
    pub hops_from_center: usize,
    /// 2D layout X coordinate.
    pub x: f32,
    /// 2D layout Y coordinate.
    pub y: f32,
}

/// Hop-limited 2D stargate subgraph around a center system, optionally merged with an active route.
#[derive(Debug, Clone)]
pub struct LocalSubgraph {
    /// EVE Online `solarSystemID` of the center system.
    pub center_id: i64,
    /// Laid-out nodes in the subgraph.
    pub nodes: Vec<MapNodeLayout>,
    /// Undirected stargate edges as `(u, v)` indices into `nodes`.
    pub edges: Vec<(usize, usize)>,
    /// Undirected Ansiblex Jump Bridge edges as `(u, v)` indices into `nodes`.
    pub bridge_edges: Vec<(usize, usize)>,
    /// Total distinct systems reachable within the requested hop radius.
    pub total_reachable: usize,
    /// Whether the BFS bubble was truncated by [`MAX_SUBGRAPH_NODES`].
    pub truncated: bool,
}

/// Borrowed zero-allocation view of a solar system's metadata.
#[derive(Debug, Clone, Copy)]
pub struct SystemView<'a> {
    /// Canonical solar system name.
    pub name: &'a str,
    /// Region name containing this solar system.
    pub region: &'a str,
    /// True security status (`-1.0` to `1.0`).
    pub security: f64,
}

/// Compact internal representation of a solar system stored in [`EveMap`].
struct CompactSystem {
    id: i64,
    name: String,
    name_lower: String,
    region_idx: u16,
    security: f64,
}

/// In-memory New Eden stargate graph supporting fast name lookup, BFS, Dijkstra routing, and 2D layout.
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

/// Global singleton instance of the decoded New Eden stargate graph.
static EVE_MAP: OnceLock<EveMap> = OnceLock::new();

/// Return a shared reference to the lazily initialized New Eden stargate graph.
pub fn eve_map() -> &'static EveMap {
    EVE_MAP.get_or_init(EveMap::build)
}

/// Bounds-checked little-endian binary reader for the embedded `eve_map.bin` blob.
struct MapBinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> MapBinReader<'a> {
    /// Validate the `AURAMAP1` header and construct a reader positioned after the magic bytes.
    fn new(data: &'a [u8]) -> Result<Self, &'static str> {
        if data.len() < 8 || &data[..8] != b"AURAMAP1" {
            return Err("invalid eve_map.bin magic header");
        }
        Ok(Self { data, pos: 8 })
    }

    /// Read an exact byte slice of length `len`, advancing the cursor.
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

    /// Read a little-endian `u16`.
    fn read_u16(&mut self) -> Result<u16, &'static str> {
        let b = self.read_exact(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    /// Read a little-endian `u32`.
    fn read_u32(&mut self) -> Result<u32, &'static str> {
        let b = self.read_exact(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Read a little-endian `i64`.
    fn read_i64(&mut self) -> Result<i64, &'static str> {
        let b = self.read_exact(8)?;
        Ok(i64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    /// Read a little-endian `f64`.
    fn read_f64(&mut self) -> Result<f64, &'static str> {
        let b = self.read_exact(8)?;
        Ok(f64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    /// Read a `u16`-length-prefixed UTF-8 string.
    fn read_str_u16(&mut self) -> Result<String, &'static str> {
        let len = usize::from(self.read_u16()?);
        let bytes = self.read_exact(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| "invalid UTF-8 in eve_map.bin")
    }
}

/// Log an SDE integrity error and abort when embedded `eve_map.bin` decoding fails.
fn map_bin_panic(err: &str) -> ! {
    log_diagnostic_error(AuraErrorCode::SdeIntegrityError, "eve_map.bin", err);
    panic!("Failed to decode embedded eve_map.bin: {}", err);
}

/// Return `true` if `c` is surrounding punctuation that should be stripped from system queries.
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

/// Invoke `f` with a lowercase copy of `s`, using a stack buffer for short ASCII inputs.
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

/// Read a `u32` count from `r` and convert it to `usize`, panicking with `overflow_msg` on error.
fn read_bin_count(r: &mut MapBinReader<'_>, overflow_msg: &str) -> usize {
    let raw = r.read_u32().unwrap_or_else(|e| map_bin_panic(e));
    usize::try_from(raw).unwrap_or_else(|_| map_bin_panic(overflow_msg))
}

/// Decode the region name table from `eve_map.bin`.
fn decode_regions(r: &mut MapBinReader<'_>) -> Vec<String> {
    let region_count = read_bin_count(r, "region count overflow");
    let mut regions = Vec::with_capacity(region_count);
    for _ in 0..region_count {
        regions.push(r.read_str_u16().unwrap_or_else(|e| map_bin_panic(e)));
    }
    regions.shrink_to_fit();
    regions
}

/// Decode the compact solar system records and `solarSystemID` -> dense index map.
fn decode_systems(
    r: &mut MapBinReader<'_>,
    region_count: usize,
) -> (Vec<CompactSystem>, FxHashMap<i64, u16>) {
    let sys_count = read_bin_count(r, "system count overflow");
    if sys_count > usize::from(u16::MAX) {
        map_bin_panic("system count exceeds u16 dense index range");
    }

    let mut systems = Vec::with_capacity(sys_count);
    let mut id_to_idx = FxHashMap::with_capacity_and_hasher(sys_count, Default::default());

    for idx in 0..sys_count {
        let id = r.read_i64().unwrap_or_else(|e| map_bin_panic(e));
        let region_idx = r.read_u16().unwrap_or_else(|e| map_bin_panic(e));
        if usize::from(region_idx) >= region_count {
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

    systems.shrink_to_fit();
    id_to_idx.shrink_to_fit();
    (systems, id_to_idx)
}

/// Decode a validated list of `count` system indices bounded by `sys_count`.
fn decode_index_table(
    r: &mut MapBinReader<'_>,
    count: usize,
    sys_count: usize,
    oob_msg: &str,
) -> Vec<u32> {
    let mut table = Vec::with_capacity(count);
    for _ in 0..count {
        let idx = r.read_u32().unwrap_or_else(|e| map_bin_panic(e));
        if idx as usize >= sys_count {
            map_bin_panic(oob_msg);
        }
        table.push(idx);
    }
    table.shrink_to_fit();
    table
}

/// Decode CSR adjacency offset and neighbor arrays from `eve_map.bin`.
fn decode_adjacency(r: &mut MapBinReader<'_>, sys_count: usize) -> (Vec<u32>, Vec<u16>) {
    let mut adj_offsets = Vec::with_capacity(sys_count + 1);
    for _ in 0..=sys_count {
        adj_offsets.push(r.read_u32().unwrap_or_else(|e| map_bin_panic(e)));
    }

    let adj_neighbors_len = read_bin_count(r, "neighbor count overflow");
    let mut adj_neighbors = Vec::with_capacity(adj_neighbors_len);
    for _ in 0..adj_neighbors_len {
        let nb = r.read_u32().unwrap_or_else(|e| map_bin_panic(e));
        if nb as usize >= sys_count {
            map_bin_panic("neighbor index out of bounds");
        }
        adj_neighbors.push(nb as u16);
    }

    adj_offsets.shrink_to_fit();
    adj_neighbors.shrink_to_fit();
    (adj_offsets, adj_neighbors)
}

/// Compute the Dijkstra edge traversal cost for a candidate neighbor, or `None` if forbidden.
#[inline]
fn route_edge_cost(mode: RouteMode, sec: f64, is_goal: bool) -> Option<u64> {
    match mode {
        RouteMode::Shortest => Some(1),
        RouteMode::PreferHighsec => {
            if sec >= 0.45 {
                Some(1)
            } else if sec > 0.0 {
                Some(25)
            } else {
                Some(60)
            }
        }
        RouteMode::AvoidLowNull => {
            if !is_goal && sec < 0.45 {
                None
            } else {
                Some(1)
            }
        }
    }
}

/// Reconstruct the ordered dense system index path from `start` to `goal` using Dijkstra parents.
fn reconstruct_path(parent: &[u32], start: usize, goal: usize) -> Vec<usize> {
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
    path_indices
}

/// Scratch buffers for symmetric Fruchterman-Reingold force-directed layout iterations.
struct ForceLayoutState {
    pos_x: Vec<f32>,
    pos_y: Vec<f32>,
    fx: Vec<f32>,
    fy: Vec<f32>,
}

impl ForceLayoutState {
    /// Initialize flat coordinate and force arrays from the initial concentric ring layout.
    fn from_nodes(nodes: &[MapNodeLayout]) -> Self {
        let n = nodes.len();
        Self {
            pos_x: nodes.iter().map(|node| node.x).collect(),
            pos_y: nodes.iter().map(|node| node.y).collect(),
            fx: vec![0.0f32; n],
            fy: vec![0.0f32; n],
        }
    }

    /// Accumulate symmetric pairwise repulsive forces between all node pairs.
    fn accumulate_repulsion(&mut self, k_rep: f32) {
        let n = self.pos_x.len();
        self.fx.fill(0.0);
        self.fy.fill(0.0);
        for i in 0..n {
            let xi = self.pos_x[i];
            let yi = self.pos_y[i];
            for j in (i + 1)..n {
                let dx = xi - self.pos_x[j];
                let dy = yi - self.pos_y[j];
                let dist_sq = (dx * dx + dy * dy).max(16.0);
                let inv_dist = dist_sq.sqrt().recip();
                let force = k_rep / dist_sq;
                let ux = dx * inv_dist * force;
                let uy = dy * inv_dist * force;
                self.fx[i] += ux;
                self.fy[i] += uy;
                self.fx[j] -= ux;
                self.fy[j] -= uy;
            }
        }
    }

    /// Accumulate symmetric spring attractive forces along all stargate and bridge edges.
    fn accumulate_attraction(
        &mut self,
        edges: &[(usize, usize)],
        bridge_edges: &[(usize, usize)],
        ideal_len: f32,
        k_att: f32,
    ) {
        for &(u, v) in edges.iter().chain(bridge_edges.iter()) {
            let dx = self.pos_x[v] - self.pos_x[u];
            let dy = self.pos_y[v] - self.pos_y[u];
            let dist = (dx * dx + dy * dy).sqrt().max(1.0);
            let force = (dist - ideal_len) * k_att;
            let ux = (dx / dist) * force;
            let uy = (dy / dist) * force;
            self.fx[u] += ux;
            self.fy[u] += uy;
            self.fx[v] -= ux;
            self.fy[v] -= uy;
        }
    }

    /// Apply temperature-clamped displacements, pinning `center_id` at `(0, 0)`, and return max squared step.
    fn step_positions(&mut self, nodes: &[MapNodeLayout], center_id: i64, temp: f32) -> f32 {
        let mut max_step_sq = 0.0f32;
        for (i, node) in nodes.iter().enumerate() {
            if node.system_id == center_id {
                self.pos_x[i] = 0.0;
                self.pos_y[i] = 0.0;
                continue;
            }
            let disp = (self.fx[i] * self.fx[i] + self.fy[i] * self.fy[i])
                .sqrt()
                .max(0.001);
            let step = disp.min(temp);
            let dx = (self.fx[i] / disp) * step;
            let dy = (self.fy[i] / disp) * step;
            self.pos_x[i] += dx;
            self.pos_y[i] += dy;
            let step_sq = dx * dx + dy * dy;
            if step_sq > max_step_sq {
                max_step_sq = step_sq;
            }
        }
        max_step_sq
    }

    /// Copy converged 2D coordinates back into `nodes`.
    fn write_back(&self, nodes: &mut [MapNodeLayout]) {
        for (i, node) in nodes.iter_mut().enumerate() {
            node.x = self.pos_x[i];
            node.y = self.pos_y[i];
        }
    }
}

/// Run up to 45 symmetric Fruchterman-Reingold iterations to refine subgraph node coordinates.
fn apply_force_directed_layout(
    nodes: &mut [MapNodeLayout],
    edges: &[(usize, usize)],
    bridge_edges: &[(usize, usize)],
    center_id: i64,
) {
    if nodes.len() <= 2 {
        return;
    }
    let mut state = ForceLayoutState::from_nodes(nodes);
    let ideal_len = 85.0f32;
    let k_rep = ideal_len * ideal_len * 0.65;
    let k_att = 1.0 / (ideal_len * 1.4);

    for iter in 0..45 {
        state.accumulate_repulsion(k_rep);
        state.accumulate_attraction(edges, bridge_edges, ideal_len, k_att);
        let temp = 18.0 * (1.0 - iter as f32 / 48.0);
        let max_step_sq = state.step_positions(nodes, center_id, temp);
        if iter > 0 && max_step_sq < 0.25 * 0.25 {
            break;
        }
    }

    state.write_back(nodes);
}

impl EveMap {
    /// Decode the embedded `eve_map.bin` asset into an in-memory [`EveMap`].
    fn build() -> Self {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/eve_map.bin"));
        Self::from_bin_bytes(bytes)
    }

    /// Decode an `AURAMAP1` binary buffer into an [`EveMap`].
    fn from_bin_bytes(bytes: &[u8]) -> Self {
        let mut r = MapBinReader::new(bytes).unwrap_or_else(|e| map_bin_panic(e));
        let regions = decode_regions(&mut r);
        let (systems, id_to_idx) = decode_systems(&mut r, regions.len());
        let sys_count = systems.len();
        let sorted_name_indices = decode_index_table(
            &mut r,
            sys_count,
            sys_count,
            "sorted name index out of bounds",
        );
        let multi_word_count = read_bin_count(&mut r, "multi-word count overflow");
        let multi_word_indices = decode_index_table(
            &mut r,
            multi_word_count,
            sys_count,
            "multi-word index out of bounds",
        );
        let (adj_offsets, adj_neighbors) = decode_adjacency(&mut r, sys_count);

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

    /// Return the total number of solar systems in the map.
    pub fn system_count(&self) -> usize {
        self.systems.len()
    }

    /// Return the dense neighbor indices connected to `idx` by stargates.
    #[inline]
    fn neighbors(&self, idx: usize) -> &[u16] {
        let start = self.adj_offsets[idx] as usize;
        let end = self.adj_offsets[idx + 1] as usize;
        &self.adj_neighbors[start..end]
    }

    /// Resolve a sanitized system query (ID or case-insensitive name) to its dense index.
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

    /// Look up a solar system and return its `(solarSystemID, SolarSystem)` metadata.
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

    /// Look up a solar system and return its `(solarSystemID, SystemView)` without allocating.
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

    /// Look up a solar system and return its `(solarSystemID, canonical_name)`.
    pub fn lookup_system_name(&self, name: &str) -> Option<(i64, &str)> {
        let idx = self.lookup_idx(name)?;
        let sys = &self.systems[idx];
        Some((sys.id, sys.name.as_str()))
    }

    /// Return the canonical solar system name for a given `solarSystemID`.
    pub fn system_name(&self, id: i64) -> Option<&str> {
        let &idx = self.id_to_idx.get(&id)?;
        Some(self.systems[usize::from(idx)].name.as_str())
    }

    /// Search solar systems by case-insensitive prefix match first, then substring match, up to `limit`.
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

        if start == goal {
            return Some(self.single_system_route(start));
        }

        let avoided_mask = self.build_avoided_mask(avoided, start, goal);
        let extra_adj = self.build_bridge_adjacency(bridges);
        let path_indices = self.run_dijkstra(start, goal, &avoided_mask, &extra_adj, mode)?;
        Some(self.summarize_route(path_indices))
    }

    /// Construct a zero-jump [`RouteResult`] when origin and destination are identical.
    fn single_system_route(&self, idx: usize) -> RouteResult {
        let sys = &self.systems[idx];
        RouteResult {
            origin: sys.name.clone(),
            destination: sys.name.clone(),
            hops: vec![sys.name.clone()],
            total_jumps: 0,
            highsec_count: usize::from(sys.security >= 0.45),
            lowsec_count: usize::from(sys.security > 0.0 && sys.security < 0.45),
            nullsec_count: usize::from(sys.security <= 0.0),
            min_sec: sys.security,
            avg_sec: sys.security,
        }
    }

    /// Build a dense boolean mask of avoided systems, never excluding `start` or `goal`.
    fn build_avoided_mask(&self, avoided: &[String], start: usize, goal: usize) -> Vec<bool> {
        let mut mask = vec![false; self.systems.len()];
        for s in avoided {
            if let Some(idx) = self.lookup_idx(s)
                && idx != start
                && idx != goal
            {
                mask[idx] = true;
            }
        }
        mask
    }

    /// Build bidirectional adjacency lists for custom Ansiblex Jump Bridge pairs.
    fn build_bridge_adjacency(&self, bridges: &[(String, String)]) -> FxHashMap<u16, Vec<u16>> {
        let mut extra_adj: FxHashMap<u16, Vec<u16>> = FxHashMap::default();
        for (a, b) in bridges {
            if let (Some(ia), Some(ib)) = (self.lookup_idx(a), self.lookup_idx(b)) {
                extra_adj.entry(ia as u16).or_default().push(ib as u16);
                extra_adj.entry(ib as u16).or_default().push(ia as u16);
            }
        }
        extra_adj
    }

    /// Run Dijkstra's shortest-path search from `start` to `goal` and return dense path indices.
    fn run_dijkstra(
        &self,
        start: usize,
        goal: usize,
        avoided_mask: &[bool],
        extra_adj: &FxHashMap<u16, Vec<u16>>,
        mode: RouteMode,
    ) -> Option<Vec<usize>> {
        let n = self.systems.len();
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
                let Some(edge_cost) =
                    route_edge_cost(mode, self.systems[nxt].security, nxt == goal)
                else {
                    continue;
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
        Some(reconstruct_path(&parent, start, goal))
    }

    /// Aggregate system names and security statistics for a resolved route path.
    fn summarize_route(&self, path_indices: Vec<usize>) -> RouteResult {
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
        RouteResult {
            origin: hops.first().cloned().unwrap_or_default(),
            destination: hops.last().cloned().unwrap_or_default(),
            total_jumps: hops.len().saturating_sub(1),
            hops,
            highsec_count: high,
            lowsec_count: low,
            nullsec_count: null,
            min_sec: if min_sec.is_finite() { min_sec } else { 0.0 },
            avg_sec: sum_sec / len_f,
        }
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

        let (mut hop_map, total_reachable, truncated) =
            self.collect_bfs_hop_ring(center_idx, clamped_hops);
        let max_ring = self.inject_route_nodes(&mut hop_map, route_hops, clamped_hops);
        let (mut nodes, node_idx_by_sys) = self.layout_initial_rings(&hop_map, max_ring);
        let edges = self.collect_subgraph_edges(&node_idx_by_sys);
        let bridge_edges = self.collect_bridge_edges(bridges, &node_idx_by_sys);

        apply_force_directed_layout(&mut nodes, &edges, &bridge_edges, center_id);

        Some(LocalSubgraph {
            center_id,
            nodes,
            edges,
            bridge_edges,
            total_reachable,
            truncated,
        })
    }

    /// Collect up to [`MAX_SUBGRAPH_NODES`] systems within `clamped_hops` of `center_idx` via BFS.
    fn collect_bfs_hop_ring(
        &self,
        center_idx: usize,
        clamped_hops: usize,
    ) -> (FxHashMap<usize, usize>, usize, bool) {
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
        (hop_map, total_reachable, truncated)
    }

    /// Merge active route systems into `hop_map` up to [`MAX_ROUTE_SUBGRAPH_NODES`], returning `max_ring`.
    fn inject_route_nodes(
        &self,
        hop_map: &mut FxHashMap<usize, usize>,
        route_hops: &[String],
        initial_max_ring: usize,
    ) -> usize {
        let mut max_ring = initial_max_ring;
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
        max_ring
    }

    /// Place subgraph nodes onto concentric hop rings sorted deterministically by `solarSystemID`.
    fn layout_initial_rings(
        &self,
        hop_map: &FxHashMap<usize, usize>,
        max_ring: usize,
    ) -> (Vec<MapNodeLayout>, HashMap<usize, usize>) {
        let mut nodes: Vec<MapNodeLayout> = Vec::with_capacity(hop_map.len());
        let mut node_idx_by_sys: HashMap<usize, usize> = HashMap::with_capacity(hop_map.len());

        let mut by_ring: HashMap<usize, Vec<(i64, usize)>> = HashMap::new();
        for (&sys_idx, &h) in hop_map {
            by_ring
                .entry(h)
                .or_default()
                .push((self.systems[sys_idx].id, sys_idx));
        }
        for ring in by_ring.values_mut() {
            ring.sort_unstable_by_key(|&(id, _)| id);
        }

        for h in 0..=max_ring {
            let Some(ring) = by_ring.get(&h) else {
                continue;
            };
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

        (nodes, node_idx_by_sys)
    }

    /// Collect deduplicated undirected stargate edges between systems present in `node_idx_by_sys`.
    fn collect_subgraph_edges(
        &self,
        node_idx_by_sys: &HashMap<usize, usize>,
    ) -> Vec<(usize, usize)> {
        let mut edges = Vec::new();
        let mut seen_edges = HashSet::new();
        for (&sys_idx, &u) in node_idx_by_sys {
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
        edges
    }

    /// Collect deduplicated Ansiblex Jump Bridge edges whose endpoints both appear in the subgraph.
    fn collect_bridge_edges(
        &self,
        bridges: &[(String, String)],
        node_idx_by_sys: &HashMap<usize, usize>,
    ) -> Vec<(usize, usize)> {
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
        bridge_edges
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a small deterministic synthetic graph for unit testing routing and subgraph logic.
    ///
    /// Topology (undirected stargates):
    ///   Alpha (0.9) -- Beta (0.7) -- Gamma (0.5) -- Delta (0.8)
    ///        \                                        /
    ///         +---- LowGate (0.2) --- NullPipe (-0.5)+
    ///   Isolated (0.6) (disconnected)
    fn sample_map() -> EveMap {
        let regions = vec!["The Forge".to_string(), "Syndicate".to_string()];
        let specs: &[(i64, &str, u16, f64)] = &[
            (3000_0001, "Alpha", 0, 0.9),
            (3000_0002, "Beta", 0, 0.7),
            (3000_0003, "Gamma", 0, 0.5),
            (3000_0004, "Delta", 0, 0.8),
            (3000_0005, "LowGate", 1, 0.2),
            (3000_0006, "NullPipe", 1, -0.5),
            (3000_0007, "Isolated", 1, 0.6),
        ];

        let mut systems = Vec::with_capacity(specs.len());
        let mut id_to_idx = FxHashMap::default();
        for (idx, &(id, name, region_idx, security)) in specs.iter().enumerate() {
            id_to_idx.insert(id, idx as u16);
            systems.push(CompactSystem {
                id,
                name: name.to_string(),
                name_lower: name.to_lowercase(),
                region_idx,
                security,
            });
        }

        let mut sorted_name_indices: Vec<u32> = (0..systems.len() as u32).collect();
        sorted_name_indices.sort_by(|&a, &b| {
            systems[a as usize]
                .name_lower
                .cmp(&systems[b as usize].name_lower)
        });

        let undirected: &[(u16, u16)] = &[(0, 1), (1, 2), (2, 3), (0, 4), (4, 5), (5, 3)];
        let mut lists = vec![Vec::<u16>::new(); systems.len()];
        for &(u, v) in undirected {
            lists[usize::from(u)].push(v);
            lists[usize::from(v)].push(u);
        }

        let mut adj_offsets = Vec::with_capacity(systems.len() + 1);
        let mut adj_neighbors = Vec::new();
        adj_offsets.push(0u32);
        for list in lists {
            adj_neighbors.extend(list);
            adj_offsets.push(adj_neighbors.len() as u32);
        }

        EveMap {
            regions,
            systems,
            id_to_idx,
            sorted_name_indices,
            multi_word_indices: Vec::new(),
            adj_offsets,
            adj_neighbors,
        }
    }

    #[test]
    fn sanitize_and_lookup_handle_html_and_ids() {
        let map = sample_map();
        assert_eq!(
            sanitize_system_query("<url=showinfo:5//30000001>Alpha</url>"),
            "Alpha"
        );
        assert_eq!(sanitize_system_query("  (Beta)! "), "Beta");
        assert_eq!(map.lookup_id("alpha"), Some(3000_0001));
        assert_eq!(map.lookup_id("30000004"), Some(3000_0004));
        assert_eq!(map.system_name(3000_0006), Some("NullPipe"));
        assert!(map.lookup_id("NonExistent").is_none());
    }

    #[test]
    fn route_modes_and_avoidance_select_expected_paths() {
        let map = sample_map();

        let same = map
            .find_route("Alpha", "Alpha", &[], RouteMode::Shortest)
            .expect("same-system route");
        assert_eq!(same.total_jumps, 0);
        assert_eq!(same.hops, vec!["Alpha"]);
        assert_eq!(same.highsec_count, 1);

        let prefer_hs = map
            .find_route("Alpha", "Delta", &[], RouteMode::PreferHighsec)
            .expect("highsec route");
        assert_eq!(prefer_hs.hops, vec!["Alpha", "Beta", "Gamma", "Delta"]);
        assert_eq!(prefer_hs.highsec_count, 4);
        assert_eq!(prefer_hs.lowsec_count, 0);
        assert_eq!(prefer_hs.nullsec_count, 0);

        let avoided = vec!["Beta".to_string()];
        let via_low_null = map
            .find_route("Alpha", "Delta", &avoided, RouteMode::Shortest)
            .expect("fallback low/null route");
        assert_eq!(
            via_low_null.hops,
            vec!["Alpha", "LowGate", "NullPipe", "Delta"]
        );
        assert_eq!(via_low_null.lowsec_count, 1);
        assert_eq!(via_low_null.nullsec_count, 1);

        let blocked = map.find_route("Alpha", "Delta", &avoided, RouteMode::AvoidLowNull);
        assert!(blocked.is_none());

        assert!(
            map.find_route("Alpha", "Isolated", &[], RouteMode::Shortest)
                .is_none()
        );
    }

    #[test]
    fn find_route_with_bridges_uses_ansiblex_shortcut() {
        let map = sample_map();
        let bridges = vec![("Alpha".to_string(), "Delta".to_string())];
        let route = map
            .find_route_with_bridges("Alpha", "Delta", &[], &bridges, RouteMode::Shortest)
            .expect("bridge route");
        assert_eq!(route.total_jumps, 1);
        assert_eq!(route.hops, vec!["Alpha", "Delta"]);
    }

    #[test]
    fn build_subgraph_with_route_merges_route_and_bridges_and_pins_center() {
        let map = sample_map();
        let route_hops = vec!["Alpha".to_string(), "Isolated".to_string()];
        let bridges = vec![("Alpha".to_string(), "Isolated".to_string())];

        let sg = map
            .build_subgraph_with_route("Alpha", 1, &route_hops, &bridges)
            .expect("subgraph");

        assert_eq!(sg.center_id, 3000_0001);
        assert!(!sg.truncated);
        assert_eq!(sg.total_reachable, 3); // Alpha, Beta, LowGate within 1 hop
        assert_eq!(sg.nodes.len(), 4); // + Isolated injected from route_hops
        assert_eq!(sg.bridge_edges.len(), 1);
        assert!(!sg.edges.is_empty());

        let center = sg
            .nodes
            .iter()
            .find(|n| n.system_id == sg.center_id)
            .expect("center node present");
        assert_eq!(center.x, 0.0);
        assert_eq!(center.y, 0.0);
        assert!(sg.nodes.iter().all(|n| n.x.is_finite() && n.y.is_finite()));
    }

    #[test]
    fn route_edge_cost_matches_security_policies() {
        assert_eq!(route_edge_cost(RouteMode::Shortest, -1.0, false), Some(1));
        assert_eq!(
            route_edge_cost(RouteMode::PreferHighsec, 0.5, false),
            Some(1)
        );
        assert_eq!(
            route_edge_cost(RouteMode::PreferHighsec, 0.2, false),
            Some(25)
        );
        assert_eq!(
            route_edge_cost(RouteMode::PreferHighsec, 0.0, false),
            Some(60)
        );
        assert_eq!(route_edge_cost(RouteMode::AvoidLowNull, 0.2, false), None);
        assert_eq!(route_edge_cost(RouteMode::AvoidLowNull, 0.2, true), Some(1));
    }
}
