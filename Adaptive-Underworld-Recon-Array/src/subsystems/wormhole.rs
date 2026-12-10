// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Anokis Wormhole Chain Mapper (100% Pure Rust):
// - J-Space & K-Space topology with cross-link support (`extra_links`)
// - Case-insensitive canonical lookup (incl. Thera) + J-number C1-C6 heuristic
// - Full 4-state MassState (`Fresh`/`Reduced`/`Critical`/`Verge`) & 4-state
//   LifetimeState (`Stable`/`EndOfLife`/`Critical`/`NoTimer`)
// - Non-destructive `set_home_system` preserving existing chain & signatures
// - Probe Scanner parser supporting multi-line AND collapsed single-line pastes
// - Rolling mass jump logger, static exits, weather effects, JSON save/load

//! Anokis wormhole chain mapper: 2D chain graph, mass/lifetime tracking, rolling mass jump logger, Probe Scanner signature parser, and JSON persistence.

use crate::core::eve_data::{WormholeTypeInfo, wormhole_data};
use crate::core::fast_hash::{FxHashMap, FxHashSet};
use chrono::Utc;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

const MAX_CHAIN_NODES: usize = 500;
const MAX_SIGS_PER_NODE: usize = 500;
const MAX_PROBE_SCAN_INPUT_BYTES: usize = 2 * 1024 * 1024;

#[inline]
fn cap_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[inline]
fn contains_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(n.len())
        .any(|w| w.eq_ignore_ascii_case(n))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MassState {
    Fresh,
    Reduced,
    Critical,
    Verge,
}

impl MassState {
    pub fn as_str(&self) -> &'static str {
        match self {
            MassState::Fresh => "Fresh (>50%)",
            MassState::Reduced => "Reduced (<50%)",
            MassState::Critical => "Crit (<10%)",
            MassState::Verge => "Verge of Collapse",
        }
    }

    pub const ALL: [MassState; 4] = [
        MassState::Fresh,
        MassState::Reduced,
        MassState::Critical,
        MassState::Verge,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LifetimeState {
    Stable,
    EndOfLife,
    Critical,
    NoTimer,
}

impl LifetimeState {
    pub fn as_str(&self) -> &'static str {
        match self {
            LifetimeState::Stable => "Stable (>4h)",
            LifetimeState::EndOfLife => "EOL (<4h)",
            LifetimeState::Critical => "Critical (<1h)",
            LifetimeState::NoTimer => "No Timer",
        }
    }

    pub const ALL: [LifetimeState; 4] = [
        LifetimeState::Stable,
        LifetimeState::EndOfLife,
        LifetimeState::Critical,
        LifetimeState::NoTimer,
    ];
}

pub const SIGNATURE_GROUPS: &[&str] = &[
    "Wormhole",
    "Data Site",
    "Relic Site",
    "Gas Site",
    "Combat Site",
    "Ore Site",
    "Cosmic Signature",
];

pub const WH_CLASS_OPTIONS: &[&str] = &[
    "Auto", "C1", "C2", "C3", "C4", "C5", "C6", "Thera", "Pochven", "Highsec", "Lowsec", "Nullsec",
];

fn default_updated_at() -> String {
    Utc::now().format("%H:%M:%S").to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CosmicSignature {
    pub sig_id: String,
    pub group: String,
    pub name: String,
    pub signal_pct: String,
    #[serde(default = "default_updated_at")]
    pub updated_at: String,
}

fn default_timestamp() -> i64 {
    Utc::now().timestamp()
}

fn default_lifetime() -> u32 {
    24
}

/// Optional cross-link / loop connection between two existing nodes in the chain.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WormholeExtraLink {
    pub from_id: usize,
    pub to_id: usize,
    pub wh_type: String,
    pub source_sig_id: String,
    pub target_sig_id: String,
    pub mass_state: MassState,
    pub lifetime_state: LifetimeState,
    pub is_locked: bool,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WormholeNode {
    pub id: usize,
    pub system_name: String,
    pub wh_class: String,
    pub effect: Option<String>,
    pub statics: Vec<String>,
    pub parent_id: Option<usize>,
    pub incoming_wh_type: String,
    pub mass_state: MassState,
    pub lifetime_state: LifetimeState,
    #[serde(default = "default_timestamp")]
    pub created_at_utc: i64,
    #[serde(default)]
    pub max_mass_kg: u64,
    #[serde(default)]
    pub jump_mass_kg: u64,
    #[serde(default)]
    pub mass_used_kg: u64,
    #[serde(default = "default_lifetime")]
    pub lifetime_hours: u32,
    pub notes: String,
    pub signatures: Vec<CosmicSignature>,
}

impl WormholeNode {
    pub fn remaining_hours(&self) -> f64 {
        if self.parent_id.is_none()
            || self.lifetime_hours == 0
            || self.lifetime_state == LifetimeState::NoTimer
        {
            return f64::INFINITY;
        }
        let elapsed_secs = Utc::now()
            .timestamp()
            .saturating_sub(self.created_at_utc)
            .max(0) as f64;
        (self.lifetime_hours as f64) - (elapsed_secs / 3600.0)
    }

    pub fn is_expired(&self) -> bool {
        self.parent_id.is_some()
            && self.lifetime_state != LifetimeState::NoTimer
            && self.remaining_hours() <= 0.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WormholeChain {
    pub nodes: Vec<WormholeNode>,
    pub next_id: usize,
    #[serde(default)]
    pub extra_links: Vec<WormholeExtraLink>,
    #[serde(skip)]
    revision: u64,
}

impl Default for WormholeChain {
    fn default() -> Self {
        let mut chain = Self {
            nodes: Vec::new(),
            next_id: 1,
            extra_links: Vec::new(),
            revision: 0,
        };
        chain.add_system("J115405", None, "HOME");
        chain
    }
}

/// Classify an unknown `J######` system into C1–C6 using Python's numeric range heuristic.
fn classify_j_number(key: &str) -> &'static str {
    if let Ok(num) = key[1..].parse::<u32>() {
        if num < 110_000 {
            "C1"
        } else if num < 130_000 {
            "C2"
        } else if num < 150_000 {
            "C3"
        } else if num < 180_000 {
            "C4"
        } else if num < 210_000 {
            "C5"
        } else {
            "C6"
        }
    } else {
        "J-Space"
    }
}

fn normalize_sig_group(raw: &str) -> String {
    if contains_ascii_ci(raw, "wormhole") {
        "Wormhole".to_string()
    } else if contains_ascii_ci(raw, "data") {
        "Data Site".to_string()
    } else if contains_ascii_ci(raw, "relic") {
        "Relic Site".to_string()
    } else if contains_ascii_ci(raw, "gas") {
        "Gas Site".to_string()
    } else if contains_ascii_ci(raw, "combat") {
        "Combat Site".to_string()
    } else if contains_ascii_ci(raw, "ore") {
        "Ore Site".to_string()
    } else if raw.trim().is_empty() {
        "Cosmic Signature".to_string()
    } else {
        raw.trim().to_string()
    }
}

fn strip_collapsed_chunk_into(
    chunk: &str,
    re_dist: &Regex,
    re_pct: &Regex,
    cleaned_out: &mut String,
) {
    cleaned_out.clear();
    let bytes = chunk.as_bytes();
    let len = bytes.len();
    let mut pos = 0usize;
    let mut next_dist = re_dist.find_at(chunk, 0);
    let mut next_pct = re_pct.find_at(chunk, 0);

    while pos < len {
        while let Some(m) = next_dist
            && m.start() < pos
        {
            next_dist = re_dist.find_at(chunk, pos);
        }
        while let Some(m) = next_pct
            && m.start() < pos
        {
            next_pct = re_pct.find_at(chunk, pos);
        }

        if let Some(m) = next_dist
            && m.start() == pos
        {
            pos = m.end();
            next_dist = re_dist.find_at(chunk, pos);
            continue;
        }
        if let Some(m) = next_pct
            && m.start() == pos
        {
            pos = m.end();
            next_pct = re_pct.find_at(chunk, pos);
            continue;
        }
        if chunk[pos..].starts_with("Cosmic Signature") {
            pos += "Cosmic Signature".len();
            continue;
        }
        if chunk[pos..].starts_with("Cosmic Anomaly") {
            pos += "Cosmic Anomaly".len();
            continue;
        }

        let mut next_stop = len;
        if let Some(m) = next_dist {
            next_stop = next_stop.min(m.start());
        }
        if let Some(m) = next_pct {
            next_stop = next_stop.min(m.start());
        }
        if let Some(rel) = chunk[pos..next_stop].find("Cosmic ") {
            next_stop = pos + rel;
        }

        if next_stop > pos {
            cleaned_out.push_str(&chunk[pos..next_stop]);
            pos = next_stop;
        } else if let Some(ch) = chunk[pos..].chars().next() {
            cleaned_out.push(ch);
            pos += ch.len_utf8();
        } else {
            break;
        }
    }
}

fn strip_sig_group_literals_into(cleaned: &str, name_out: &mut String) {
    const LITERALS: [&str; 6] = [
        "Wormhole",
        "Data Site",
        "Relic Site",
        "Gas Site",
        "Combat Site",
        "Ore Site",
    ];
    name_out.clear();
    let len = cleaned.len();
    let mut pos = 0usize;
    while pos < len {
        let rest = &cleaned[pos..];
        let mut matched_len = 0usize;
        for lit in LITERALS {
            if rest.starts_with(lit) {
                matched_len = lit.len();
                break;
            }
        }
        if matched_len > 0 {
            pos += matched_len;
            continue;
        }
        if let Some(ch) = rest.chars().next() {
            name_out.push(ch);
            pos += ch.len_utf8();
        } else {
            break;
        }
    }
}

/// Optional metadata overrides when inserting a system into a wormhole chain.
#[derive(Debug, Clone, Copy)]
pub struct WormholeSystemOptions<'a> {
    pub class_override: Option<&'a str>,
    pub mass_state: MassState,
    pub lifetime_state: LifetimeState,
    pub lifetime_hours_override: Option<u32>,
}

impl Default for WormholeSystemOptions<'_> {
    fn default() -> Self {
        Self {
            class_override: None,
            mass_state: MassState::Fresh,
            lifetime_state: LifetimeState::Stable,
            lifetime_hours_override: None,
        }
    }
}

impl WormholeChain {
    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[inline]
    fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn lookup_wormhole_type(code: &str) -> Option<&'static WormholeTypeInfo> {
        let trimmed = code.trim();
        if trimmed.is_empty() {
            return None;
        }
        let types = &wormhole_data().wormhole_types;
        let bytes = trimmed.as_bytes();
        if bytes.len() <= 32 && bytes.is_ascii() {
            let mut buf = [0u8; 32];
            for (dst, &src) in buf[..bytes.len()].iter_mut().zip(bytes) {
                *dst = src.to_ascii_uppercase();
            }
            if let Ok(upper) = std::str::from_utf8(&buf[..bytes.len()]) {
                return types.get(upper);
            }
        }
        let key = trimmed.to_uppercase();
        types.get(&key)
    }

    pub fn lookup_system_metadata(name: &str) -> (String, Option<String>, Vec<String>) {
        let trimmed = name.trim();
        let data = wormhole_data();

        // Case-insensitive match against `canonical_wh_systems` (fixes `"Thera"` mixed-case key!)
        if let Some((_, canon)) = data
            .canonical_wh_systems
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(trimmed))
        {
            return (
                canon.class_label(),
                canon.effect.clone(),
                canon.statics.clone(),
            );
        }

        let tb = trimmed.as_bytes();
        if tb.len() == 7
            && matches!(tb[0], b'J' | b'j')
            && tb[1..].iter().all(|b| b.is_ascii_digit())
        {
            return (classify_j_number(trimmed).to_string(), None, Vec::new());
        }

        // Check K-Space map without cloning SolarSystem strings
        if let Some((_, view)) = crate::subsystems::map::eve_map().lookup_system_view(trimmed) {
            let cls = if view.security >= 0.45 {
                "Highsec"
            } else if view.security > 0.0 {
                "Lowsec"
            } else {
                "Nullsec"
            };
            return (cls.to_string(), None, Vec::new());
        }
        ("Unknown".to_string(), None, Vec::new())
    }

    pub fn add_system(&mut self, name: &str, parent_id: Option<usize>, wh_type: &str) -> usize {
        self.add_system_with_options(name, parent_id, wh_type, WormholeSystemOptions::default())
    }

    pub fn add_system_with_options(
        &mut self,
        name: &str,
        parent_id: Option<usize>,
        wh_type: &str,
        opts: WormholeSystemOptions<'_>,
    ) -> usize {
        if self.nodes.len() >= MAX_CHAIN_NODES {
            return parent_id
                .or_else(|| self.nodes.first().map(|n| n.id))
                .unwrap_or(0);
        }
        let trimmed = name.trim();
        let wh_code = wh_type.trim().to_uppercase();
        let (auto_class, effect, statics) = Self::lookup_system_metadata(trimmed);
        let wh_class = match opts.class_override {
            Some(c) if !c.is_empty() && !c.eq_ignore_ascii_case("Auto") => c.to_string(),
            _ => auto_class,
        };
        let wh_info = Self::lookup_wormhole_type(&wh_code);
        let max_mass_kg = wh_info.map(|w| w.max_mass_kg).unwrap_or(2_000_000_000);
        let jump_mass_kg = wh_info.map(|w| w.jump_mass_kg).unwrap_or(300_000_000);
        let lifetime_hours = opts
            .lifetime_hours_override
            .unwrap_or_else(|| wh_info.map(|w| w.lifetime_hours).unwrap_or(24));

        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.nodes.push(WormholeNode {
            id,
            system_name: trimmed.to_string(),
            wh_class,
            effect,
            statics,
            parent_id,
            incoming_wh_type: wh_code,
            mass_state: opts.mass_state,
            lifetime_state: opts.lifetime_state,
            created_at_utc: Utc::now().timestamp(),
            max_mass_kg,
            jump_mass_kg,
            mass_used_kg: 0,
            lifetime_hours,
            notes: String::new(),
            signatures: Vec::new(),
        });
        self.bump_revision();
        id
    }

    /// Non-destructive Set Home: preserves all existing nodes, links, and signatures.
    /// If `name` already exists in the chain, promotes it to Home by reversing parent pointers
    /// along the path from `target_id` up to `old_root` (preserving the tree invariant).
    /// Otherwise updates the existing root or prepends a new root.
    pub fn set_home_system(&mut self, name: &str, class_override: Option<&str>) -> usize {
        let trimmed = name.trim();
        if let Some(idx) = self
            .nodes
            .iter()
            .position(|n| n.system_name.eq_ignore_ascii_case(trimmed))
        {
            let target_id = self.nodes[idx].id;

            // Collect path of indices from `idx` up to its root (with cycle guard)
            let mut path = Vec::with_capacity(8);
            let mut seen = FxHashSet::default();
            let mut cur_idx = Some(idx);
            while let Some(ci) = cur_idx {
                if !seen.insert(ci) {
                    break;
                }
                path.push(ci);
                cur_idx = self.nodes[ci]
                    .parent_id
                    .and_then(|pid| self.nodes.iter().position(|n| n.id == pid));
            }

            // Reverse parent pointers along the path from target up to old_root
            if path.len() > 1 {
                let prev_whs: Vec<String> = path
                    .iter()
                    .map(|&i| self.nodes[i].incoming_wh_type.clone())
                    .collect();
                for k in 1..path.len() {
                    let child_node_idx = path[k];
                    let new_parent_id = self.nodes[path[k - 1]].id;
                    self.nodes[child_node_idx].parent_id = Some(new_parent_id);
                    let edge_wh = &prev_whs[k - 1];
                    self.nodes[child_node_idx].incoming_wh_type =
                        if edge_wh.is_empty() || edge_wh == "HOME" {
                            "K162".to_string()
                        } else {
                            edge_wh.clone()
                        };
                }
            }

            // Attach any other stray roots (if chain had disconnected components) under target_id
            for n in &mut self.nodes {
                if n.parent_id.is_none() && n.id != target_id {
                    n.parent_id = Some(target_id);
                    if n.incoming_wh_type == "HOME" || n.incoming_wh_type.is_empty() {
                        n.incoming_wh_type = "K162".to_string();
                    }
                }
            }

            let node = &mut self.nodes[idx];
            node.parent_id = None;
            node.incoming_wh_type = "HOME".to_string();
            if let Some(c) = class_override
                && !c.is_empty()
                && !c.eq_ignore_ascii_case("Auto")
            {
                node.wh_class = c.to_string();
            }
            self.bump_revision();
            return target_id;
        }

        if let Some(root) = self.nodes.iter_mut().find(|n| n.parent_id.is_none()) {
            let (auto_cls, effect, statics) = Self::lookup_system_metadata(trimmed);
            root.system_name = trimmed.to_string();
            root.wh_class = match class_override {
                Some(c) if !c.is_empty() && !c.eq_ignore_ascii_case("Auto") => c.to_string(),
                _ => auto_cls,
            };
            root.effect = effect;
            root.statics = statics;
            let id = root.id;
            self.bump_revision();
            return id;
        }

        self.add_system_with_options(
            trimmed,
            None,
            "HOME",
            WormholeSystemOptions {
                class_override,
                mass_state: MassState::Fresh,
                lifetime_state: LifetimeState::Stable,
                lifetime_hours_override: Some(0),
            },
        )
    }

    /// Add a cross-link / loop edge between two existing systems in the chain.
    pub fn add_extra_link(&mut self, from_id: usize, to_id: usize, wh_type: &str) {
        if from_id == to_id {
            return;
        }
        let has_from = self.nodes.iter().any(|n| n.id == from_id);
        let has_to = self.nodes.iter().any(|n| n.id == to_id);
        if !has_from || !has_to {
            return;
        }
        if self
            .extra_links
            .iter()
            .any(|l| l.from_id == from_id && l.to_id == to_id)
        {
            return;
        }
        self.extra_links.push(WormholeExtraLink {
            from_id,
            to_id,
            wh_type: wh_type.trim().to_uppercase(),
            source_sig_id: String::new(),
            target_sig_id: String::new(),
            mass_state: MassState::Fresh,
            lifetime_state: LifetimeState::Stable,
            is_locked: false,
            notes: String::new(),
        });
        self.bump_revision();
    }

    pub fn log_mass_jump(&mut self, node_id: usize, mass_kg: u64) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) {
            node.mass_used_kg = node.mass_used_kg.saturating_add(mass_kg);
            if node.mass_state != MassState::Verge {
                let max_m = node.max_mass_kg.max(1);
                let pct_used = (node.mass_used_kg as f64) / (max_m as f64);
                node.mass_state = if pct_used >= 1.10 {
                    MassState::Verge
                } else if pct_used >= 0.90 {
                    MassState::Critical
                } else if pct_used >= 0.50 {
                    MassState::Reduced
                } else {
                    MassState::Fresh
                };
            }
            self.bump_revision();
        }
    }

    pub fn reset_mass(&mut self, node_id: usize) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) {
            node.mass_used_kg = 0;
            node.mass_state = MassState::Fresh;
            self.bump_revision();
        }
    }

    /// Update EOL statuses based on elapsed time; returns `(eol_count, expired_count)`.
    pub fn update_timers(&mut self) -> (usize, usize) {
        let mut eol = 0usize;
        let mut expired = 0usize;
        let mut changed = false;
        for node in &mut self.nodes {
            if node.parent_id.is_none() || node.lifetime_state == LifetimeState::NoTimer {
                continue;
            }
            let rem = node.remaining_hours();
            let prev = node.lifetime_state;
            if rem <= 0.0 {
                node.lifetime_state = LifetimeState::Critical;
                expired += 1;
            } else if rem <= 1.0 {
                node.lifetime_state = LifetimeState::Critical;
                eol += 1;
            } else if rem <= 4.0 {
                node.lifetime_state = LifetimeState::EndOfLife;
                eol += 1;
            }
            if node.lifetime_state != prev {
                changed = true;
            }
        }
        if changed {
            self.bump_revision();
        }
        (eol, expired)
    }

    /// Remove all expired non-root wormhole branches and their descendants.
    pub fn clear_expired(&mut self) -> usize {
        let expired_ids: Vec<usize> = self
            .nodes
            .iter()
            .filter(|n| n.is_expired())
            .map(|n| n.id)
            .collect();
        let before = self.nodes.len();
        for id in expired_ids {
            self.remove_system(id);
        }
        before.saturating_sub(self.nodes.len())
    }

    /// Auto-track a pilot jump from EVE Local chat: selects existing node or appends child to `active_node_id`.
    pub fn track_pilot_jump(&mut self, system_name: &str, active_node_id: usize) -> usize {
        let trimmed = system_name.trim();
        if trimmed.is_empty() {
            return active_node_id;
        }
        if let Some(existing) = self
            .nodes
            .iter()
            .find(|n| n.system_name.eq_ignore_ascii_case(trimmed))
        {
            return existing.id;
        }
        let parent = if self.nodes.iter().any(|n| n.id == active_node_id) {
            Some(active_node_id)
        } else {
            self.nodes.first().map(|n| n.id)
        };
        self.add_system(trimmed, parent, "K162")
    }

    pub fn remove_system(&mut self, id: usize) {
        let mut to_remove = vec![id];
        let mut idx = 0;
        while idx < to_remove.len() {
            let cur = to_remove[idx];
            for n in &self.nodes {
                if n.parent_id == Some(cur) && !to_remove.contains(&n.id) {
                    to_remove.push(n.id);
                }
            }
            idx += 1;
        }
        let before_nodes = self.nodes.len();
        let before_links = self.extra_links.len();
        self.nodes.retain(|n| !to_remove.contains(&n.id));
        self.extra_links
            .retain(|l| !to_remove.contains(&l.from_id) && !to_remove.contains(&l.to_id));
        if self.nodes.len() != before_nodes || self.extra_links.len() != before_links {
            self.bump_revision();
        }
    }

    pub fn remove_signature(&mut self, node_id: usize, sig_id: &str) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) {
            let before = node.signatures.len();
            node.signatures
                .retain(|s| !s.sig_id.eq_ignore_ascii_case(sig_id));
            if node.signatures.len() != before {
                self.bump_revision();
            }
        }
    }

    /// Sanitize a deserialized chain: enforce node/sig soft caps, ensure `next_id > max(node.id)`,
    /// clear dangling/self/cyclic `parent_id`s, and prune invalid or duplicate `extra_links`.
    pub fn sanitize_after_load(&mut self) {
        if self.nodes.len() > MAX_CHAIN_NODES {
            self.nodes.truncate(MAX_CHAIN_NODES);
        }
        for node in &mut self.nodes {
            if node.signatures.len() > MAX_SIGS_PER_NODE {
                node.signatures.truncate(MAX_SIGS_PER_NODE);
            }
        }

        let mut valid_ids: FxHashSet<usize> =
            FxHashSet::with_capacity_and_hasher(self.nodes.len(), Default::default());
        let mut id_to_idx: FxHashMap<usize, usize> =
            FxHashMap::with_capacity_and_hasher(self.nodes.len(), Default::default());
        let mut max_id = 0usize;
        for (idx, n) in self.nodes.iter().enumerate() {
            valid_ids.insert(n.id);
            id_to_idx.entry(n.id).or_insert(idx);
            if n.id > max_id {
                max_id = n.id;
            }
        }
        self.next_id = self.next_id.max(max_id.saturating_add(1)).max(1);

        // Clear self-parent and dangling parent_ids
        for n in &mut self.nodes {
            if let Some(pid) = n.parent_id
                && (pid == n.id || !valid_ids.contains(&pid))
            {
                n.parent_id = None;
            }
        }

        // Break any cycles in parent_id using 3-color DFS (0=unvisited, 1=visiting, 2=acyclic)
        let mut state = vec![0u8; self.nodes.len()];
        let mut trail = Vec::new();
        for start in 0..self.nodes.len() {
            if state[start] != 0 {
                continue;
            }
            trail.clear();
            let mut cur = start;
            while state[cur] == 0 {
                state[cur] = 1;
                trail.push(cur);
                let Some(pid) = self.nodes[cur].parent_id else {
                    break;
                };
                let Some(&pidx) = id_to_idx.get(&pid) else {
                    self.nodes[cur].parent_id = None;
                    break;
                };
                if state[pidx] == 1 {
                    self.nodes[cur].parent_id = None;
                    break;
                } else if state[pidx] == 2 {
                    break;
                }
                cur = pidx;
            }
            for &vis in &trail {
                state[vis] = 2;
            }
        }

        // Prune invalid or duplicate extra_links
        let mut seen_links: FxHashSet<(usize, usize)> =
            FxHashSet::with_capacity_and_hasher(self.extra_links.len(), Default::default());
        self.extra_links.retain(|l| {
            l.from_id != l.to_id
                && valid_ids.contains(&l.from_id)
                && valid_ids.contains(&l.to_id)
                && seen_links.insert((l.from_id, l.to_id))
        });

        self.bump_revision();
    }

    /// Upsert a cosmic signature by `sig_id` (used by both manual add and probe scanner ingest).
    pub fn add_or_update_signature(
        &mut self,
        node_id: usize,
        sig_id: &str,
        group: &str,
        name: &str,
        signal_pct: &str,
    ) -> bool {
        let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) else {
            return false;
        };
        let norm_id = sig_id.trim().to_uppercase();
        if norm_id.is_empty() {
            return false;
        }
        let norm_group = normalize_sig_group(group);
        let now_str = default_updated_at();

        if let Some(existing) = node.signatures.iter_mut().find(|s| s.sig_id == norm_id) {
            if !norm_group.is_empty() {
                existing.group = norm_group;
            }
            if !name.trim().is_empty() {
                existing.name = name.trim().to_string();
            }
            if !signal_pct.trim().is_empty() {
                existing.signal_pct = signal_pct.trim().to_string();
            }
            existing.updated_at = now_str;
            self.bump_revision();
            false
        } else if node.signatures.len() >= MAX_SIGS_PER_NODE {
            false
        } else {
            node.signatures.push(CosmicSignature {
                sig_id: norm_id,
                group: norm_group,
                name: name.trim().to_string(),
                signal_pct: if signal_pct.trim().is_empty() {
                    "0%".to_string()
                } else {
                    signal_pct.trim().to_string()
                },
                updated_at: now_str,
            });
            self.bump_revision();
            true
        }
    }

    /// Parse EVE Probe Scanner clipboard copy-paste into cosmic signatures for a node.
    /// Supports both multi-line tab-delimited AND collapsed single-line pastes via
    /// `\b([A-Za-z]{3}-\d{3})\b`.
    pub fn ingest_probe_scanner(&mut self, node_id: usize, raw_text: &str) -> usize {
        static RE_SIG: OnceLock<Regex> = OnceLock::new();
        static RE_PCT: OnceLock<Regex> = OnceLock::new();
        static RE_DIST: OnceLock<Regex> = OnceLock::new();

        let re_sig = RE_SIG
            .get_or_init(|| Regex::new(r"\b([A-Za-z]{3}-\d{3})\b").expect("valid static regex"));
        let re_pct = RE_PCT
            .get_or_init(|| Regex::new(r"(\d{1,3}(?:[.,]\d+)?\s*%)").expect("valid static regex"));
        let re_dist = RE_DIST.get_or_init(|| {
            Regex::new(r"(?i)\b\d+(?:[.,]\d+)?\s*(?:au|km|m)\b").expect("valid static regex")
        });

        let raw_text = cap_utf8(raw_text, MAX_PROBE_SCAN_INPUT_BYTES);
        let Some(node_idx) = self.nodes.iter().position(|n| n.id == node_id) else {
            return 0;
        };

        let spans: Vec<(usize, usize)> = re_sig
            .find_iter(raw_text)
            .map(|m| (m.start(), m.end()))
            .collect();
        if spans.is_empty() {
            return 0;
        }

        let now_str = default_updated_at();
        let node = &mut self.nodes[node_idx];
        let mut sig_index: FxHashMap<String, usize> =
            FxHashMap::with_capacity_and_hasher(node.signatures.len(), Default::default());
        for (i, s) in node.signatures.iter().enumerate() {
            sig_index.insert(s.sig_id.clone(), i);
        }

        let mut cleaned_buf = String::with_capacity(128);
        let mut name_buf = String::with_capacity(128);
        let mut pct_buf = String::with_capacity(16);
        let mut added = 0usize;
        let mut modified = false;

        for idx in 0..spans.len() {
            let (start, end) = spans[idx];
            let chunk_end = spans
                .get(idx + 1)
                .map(|&(s, _)| s)
                .unwrap_or(raw_text.len());
            let chunk = raw_text[end..chunk_end].trim();

            let mut sig_upper_buf = [0u8; 7];
            let sig_bytes = &raw_text.as_bytes()[start..end];
            let norm_id_str = if sig_bytes.len() == 7 && sig_bytes.is_ascii() {
                for (dst, &src) in sig_upper_buf.iter_mut().zip(sig_bytes) {
                    *dst = src.to_ascii_uppercase();
                }
                std::str::from_utf8(&sig_upper_buf).ok()
            } else {
                None
            };
            let norm_id_owned;
            let norm_id: &str = match norm_id_str {
                Some(s) => s,
                None => {
                    norm_id_owned = raw_text[start..end].to_uppercase();
                    &norm_id_owned
                }
            };

            pct_buf.clear();
            let (group, name_slice): (String, &str) = if chunk.contains('\t') {
                let mut g = String::new();
                let mut n_slice: &str = "";
                for raw_col in chunk.split('\t') {
                    let col = raw_col.trim();
                    if col.is_empty()
                        || col.eq_ignore_ascii_case("cosmic signature")
                        || col.eq_ignore_ascii_case("cosmic anomaly")
                        || re_dist.is_match(col)
                    {
                        continue;
                    }
                    if col.ends_with('%') {
                        pct_buf.clear();
                        for ch in col.chars() {
                            if ch != ' ' {
                                pct_buf.push(ch);
                            }
                        }
                        continue;
                    }
                    if g.is_empty()
                        && (contains_ascii_ci(col, "wormhole")
                            || contains_ascii_ci(col, "data")
                            || contains_ascii_ci(col, "relic")
                            || contains_ascii_ci(col, "gas")
                            || contains_ascii_ci(col, "combat")
                            || contains_ascii_ci(col, "ore"))
                    {
                        g = normalize_sig_group(col);
                    } else if n_slice.is_empty() {
                        n_slice = col;
                    }
                }
                if pct_buf.is_empty() {
                    if let Some(m) = re_pct.find(chunk) {
                        for ch in m.as_str().chars() {
                            if ch != ' ' {
                                pct_buf.push(ch);
                            }
                        }
                    } else {
                        pct_buf.push_str("0%");
                    }
                }
                if g.is_empty() {
                    g = "Cosmic Signature".to_string();
                }
                (g, n_slice)
            } else {
                if let Some(m) = re_pct.find(chunk) {
                    for ch in m.as_str().chars() {
                        if ch != ' ' {
                            pct_buf.push(ch);
                        }
                    }
                } else {
                    pct_buf.push_str("0%");
                }
                strip_collapsed_chunk_into(chunk, re_dist, re_pct, &mut cleaned_buf);
                let cleaned = cleaned_buf.trim();
                let g = normalize_sig_group(cleaned);
                strip_sig_group_literals_into(cleaned, &mut name_buf);
                (g, name_buf.trim())
            };

            if let Some(&existing_idx) = sig_index.get(norm_id) {
                let existing = &mut node.signatures[existing_idx];
                if !group.is_empty() {
                    existing.group = group;
                }
                if !name_slice.is_empty() {
                    existing.name = name_slice.to_string();
                }
                if !pct_buf.is_empty() {
                    existing.signal_pct = pct_buf.clone();
                }
                existing.updated_at.clone_from(&now_str);
                modified = true;
            } else if node.signatures.len() < MAX_SIGS_PER_NODE {
                let new_idx = node.signatures.len();
                let id_owned = norm_id.to_string();
                node.signatures.push(CosmicSignature {
                    sig_id: id_owned.clone(),
                    group,
                    name: name_slice.to_string(),
                    signal_pct: if pct_buf.is_empty() {
                        "0%".to_string()
                    } else {
                        pct_buf.clone()
                    },
                    updated_at: now_str.clone(),
                });
                sig_index.insert(id_owned, new_idx);
                added += 1;
                modified = true;
            }
        }

        if modified {
            self.bump_revision();
        }
        added
    }

    pub fn weather_effects(
        effect_name: &str,
        wh_class: &str,
    ) -> Option<(&'static str, &'static HashMap<String, f64>)> {
        static EMPTY_MODS: OnceLock<HashMap<String, f64>> = OnceLock::new();
        let phenom = wormhole_data().weather_phenomena.get(effect_name)?;
        let tier_ch = wh_class
            .trim_start_matches(['C', 'c'])
            .chars()
            .next()
            .filter(|c| ('1'..='6').contains(c))
            .unwrap_or('3');
        let tier = match tier_ch {
            '1' => "1",
            '2' => "2",
            '3' => "3",
            '4' => "4",
            '5' => "5",
            '6' => "6",
            _ => "3",
        };
        let mods = phenom
            .effects
            .get(tier)
            .unwrap_or_else(|| EMPTY_MODS.get_or_init(HashMap::new));
        Some((phenom.description.as_str(), mods))
    }
}
